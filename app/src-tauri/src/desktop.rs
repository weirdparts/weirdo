use crate::{Error, bundle, cli};
use anyhow::{Context, ensure};
use std::{env, fs, io::Write};
use tauri::{
    AppHandle, Manager,
    menu::{Menu, MenuItem, Submenu},
};

pub fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    type Item = (&'static str, &'static str, Option<&'static str>);
    let groups: &[(&str, &[Item])] = &[
        (
            "Project",
            &[
                ("new", "New Project…", Some("CmdOrCtrl+Shift+N")),
                ("open", "Open Folder…", Some("CmdOrCtrl+O")),
                ("save", "Save", Some("CmdOrCtrl+S")),
                ("reveal", "Show Project Folder", None),
                ("install", "Install weirdo for My Account…", None),
            ],
        ),
        (
            "Weirdo",
            &[
                ("build", "Build", Some("CmdOrCtrl+Shift+B")),
                ("cancel", "Cancel Build", None),
                ("upload", "Review Upload…", Some("CmdOrCtrl+Shift+U")),
                ("serial", "Serial Monitor", None),
                ("problems", "Problems", Some("CmdOrCtrl+Shift+M")),
                ("terminal", "Terminal", Some("Ctrl+`")),
                ("updates", "Check for Updates…", None),
                ("palette", "Command Palette", Some("CmdOrCtrl+Shift+P")),
            ],
        ),
    ];
    for (index, (name, items)) in groups.iter().enumerate() {
        let sub = Submenu::new(app, *name, true)?;
        for &(id, title, key) in *items {
            sub.append(&MenuItem::with_id(
                app,
                format!("ww-{id}"),
                title,
                true,
                key,
            )?)?;
        }
        menu.insert(&sub, index + usize::from(cfg!(target_os = "macos")))?;
    }
    Ok(menu)
}
pub fn on_menu(app: &AppHandle, event: tauri::menu::MenuEvent) {
    if let Some(id) = event.id().as_ref().strip_prefix("ww-")
        && let Some(view) = app.get_webview_window("main")
    {
        let _ = view.eval(format!(
            "window.dispatchEvent(new CustomEvent('desktop-command',{{detail:{}}}))",
            serde_json::json!(id)
        ));
    }
}

#[tauri::command]
pub async fn identify_aria(app: AppHandle) -> Result<String, Error> {
    let out = cli(&app)?.args(["--board", "aria", "info"]).output()?;
    ensure_ok(&out)?;
    Ok(String::from_utf8(out.stdout)?)
}
pub fn ensure_ok(out: &std::process::Output) -> anyhow::Result<()> {
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[tauri::command]
pub fn install_cli(app: AppHandle) -> Result<String, Error> {
    let host = env::current_exe()?;
    let exe = host.with_file_name(format!("weirdo{}", env::consts::EXE_SUFFIX));
    let tools = bundle(&app)?;
    #[cfg(unix)]
    let (dest, script) = {
        let quote = |p: &std::path::Path| -> anyhow::Result<String> {
            Ok(format!(
                "'{}'",
                p.to_str()
                    .context("Invalid installation path")?
                    .replace('\'', "'\"'\"'")
            ))
        };
        (
            env::home_dir()
                .context("No home folder")?
                .join(".local/bin/weirdo"),
            format!(
                "#!/bin/sh\nexport WEIRDO_BUNDLE={}\nexec {} \"$@\"\n",
                quote(&tools)?,
                quote(&exe)?
            ),
        )
    };
    #[cfg(windows)]
    let (dest, script) = {
        let quote = |p: &std::path::Path| p.display().to_string().replace('%', "%%");
        (
            std::path::PathBuf::from(env::var_os("LOCALAPPDATA").context("No local data folder")?)
                .join("Weirdo/bin/weirdo.cmd"),
            format!(
                "@echo off\r\nsetlocal DisableDelayedExpansion\r\nset \"WEIRDO_BUNDLE={}\"\r\n\"{}\" %*\r\n",
                quote(&tools),
                quote(&exe)
            ),
        )
    };
    let dir = dest.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(script.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    temp.persist_noclobber(&dest).with_context(|| {
        format!(
            "Could not install {}. Existing launchers are never overwritten.",
            dest.display()
        )
    })?;
    Ok(format!(
        "Installed {}. Include {} in PATH to use weirdo outside the IDE.",
        dest.display(),
        dir.display()
    ))
}

// Keep the WebView on the IDE origin. Never pass project-provided URLs
// or filesystem paths from the webview to the system opener.
#[tauri::command]
pub fn open_docs(url: String) -> Result<(), Error> {
    ensure_docs_url(&url)?;
    #[cfg(debug_assertions)]
    if std::env::var_os("WEIRDWARE_SMOKE").is_some() {
        println!("Smoke documentation link: {url}");
        return Ok(());
    }
    open_in_system(url)
}

fn ensure_docs_url(url: &str) -> anyhow::Result<()> {
    ensure!(
        matches!(
            url.strip_prefix("https://docs.weirdware.net/"),
            Some("" | "boards/chiare/" | "boards/diretta/" | "boards/aria/")
        ),
        "Unknown documentation page"
    );
    Ok(())
}

pub fn open_in_system(target: impl AsRef<std::ffi::OsStr>) -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    #[cfg(windows)]
    let program = "explorer.exe";
    let mut child = std::process::Command::new(program).arg(target).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
#[test]
fn only_known_guides_can_open_in_the_browser() {
    for path in ["", "boards/chiare/", "boards/diretta/", "boards/aria/"] {
        assert!(ensure_docs_url(&format!("https://docs.weirdware.net/{path}")).is_ok());
    }
    for url in [
        "file:///tmp/app",
        "https://docs.weirdware.net.example/",
        "https://docs.weirdware.net/@other",
        "https://docs.weirdware.net/?cmd",
        "https://docs.weirdware.net/boards/aria/../",
    ] {
        assert!(ensure_docs_url(url).is_err());
    }
}
