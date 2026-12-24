use crate::{Error, tasks::Jobs};
use anyhow::{Context, Result, ensure};
use std::time::Duration;
use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};

fn expected_url(version: &str) -> String {
    let (platform, extension) = if cfg!(target_os = "macos") {
        ("apple-darwin", "app.tar.gz")
    } else if cfg!(windows) {
        ("pc-windows-msvc", "exe")
    } else {
        ("unknown-linux-gnu", "deb")
    };
    let arch = std::env::consts::ARCH;
    format!(
        "https://github.com/weirdparts/weirdo/releases/download/v{version}/Weirdo-{version}-{arch}-{platform}.{extension}"
    )
}

async fn available(app: &AppHandle) -> Result<Option<Update>> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        .build()?;
    let mut release = updater.check().await?;
    if let Some(update) = &mut release {
        ensure!(
            update.download_url.as_str() == expected_url(&update.version),
            "Unexpected desktop download URL"
        );
        update.timeout = Some(Duration::from_secs(600));
    }
    Ok(release)
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<String>, Error> {
    Ok(available(&app).await?.map(|u| u.version))
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    jobs: State<'_, Jobs>,
    version: String,
) -> Result<(), Error> {
    // Recheck after a long editor session. Never take a URL or signature from the webview.
    let update = available(&app)
        .await?
        .filter(|u| u.version == version)
        .context("Release changed. Check for updates again.")?;
    let bytes = update.download(|_, _| {}, || {}).await?;
    jobs.ensure_idle()?;
    update.install(bytes)?;
    app.restart()
}

#[test]
fn update_policy() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(config["productName"], "Weirdo");
    assert_eq!(config["app"]["windows"][0]["title"], "Weirdo");
    let updater = &config["plugins"]["updater"];
    assert_eq!(updater["requireSignedVersion"], true);
    assert_eq!(
        updater["endpoints"],
        serde_json::json!([
            "https://github.com/weirdparts/weirdo/releases/latest/download/latest.json"
        ])
    );
    assert!(expected_url("0.2.0").contains("/v0.2.0/Weirdo-0.2.0-"));
}
