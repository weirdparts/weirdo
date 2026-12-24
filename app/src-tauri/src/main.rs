#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod assistant;
mod desktop;
#[path = "../../../crates/weirdo/src/device_lock.rs"]
mod device_lock;
mod git;
mod projects;
mod serial;
#[cfg(debug_assertions)]
mod smoke;
mod tasks;
mod terminal;
mod updates;
use anyhow::Result;
use std::{env, ffi::OsString, path::PathBuf, process::Command};
use tauri::{AppHandle, Manager};
use tauri_plugin_window_state::StateFlags;
pub struct Error(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl serde::Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{:#}", self.0))
    }
}
fn bundle(app: &AppHandle) -> Result<PathBuf> {
    #[cfg(debug_assertions)]
    if !env::current_exe()?
        .to_string_lossy()
        .contains(".app/Contents/MacOS/")
    {
        return Ok(env::current_exe()?.parent().unwrap().join("offline"));
    }
    Ok(app.path().resource_dir()?.join("offline"))
}
fn tools_path(app: &AppHandle) -> Result<OsString> {
    let mut paths = vec![
        env::current_exe()?.parent().unwrap().to_path_buf(),
        bundle(app)?.join("bin"),
    ];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    Ok(env::join_paths(paths)?)
}
fn cli(app: &AppHandle) -> Result<Command> {
    let path = env::current_exe()?
        .parent()
        .unwrap()
        .to_path_buf()
        .join(format!("weirdo{}", env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(path);
    cmd.env("WEIRDO_BUNDLE", bundle(app)?)
        .env("PATH", tools_path(app)?);
    for name in [
        "WEIRDO_OUTPUT",
        "WEIRDO_SDK",
        "WEIRDO_AG32_FABRIC",
        "CARGO_TARGET_DIR",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
    ] {
        cmd.env_remove(name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd)
}
#[tauri::command]
async fn smoke_report(app: AppHandle, message: String) -> Result<(), Error> {
    #[cfg(debug_assertions)]
    if let Some(pair) = message.strip_prefix("pair ") {
        if std::env::var_os("WEIRDWARE_SMOKE").is_some() {
            let pair = pair.to_string();
            tauri::async_runtime::spawn_blocking(move || smoke::check(&pair)).await??;
        }
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("WEIRDWARE_SMOKE").is_some() {
        eprintln!("Smoke {message}");
        if message.starts_with("FAIL") || message == "PASS" {
            app.exit(i32::from(message != "PASS"))
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = (app, message);
    Ok(())
}
fn main() {
    let mut app = tauri::Builder::default();
    // Smoke tests must not read or write the user's window layout.
    if env::var_os("WEIRDWARE_SMOKE").is_none() {
        app = app.plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .build(),
        );
    }
    app.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .menu(desktop::menu)
        .on_menu_event(desktop::on_menu)
        .manage(projects::Projects::default())
        .manage(terminal::Sessions::default())
        .manage(serial::Console::default())
        .manage(assistant::Pairing::default())
        .manage(tasks::Jobs::default())
        .on_page_load(|view, event| {
            #[cfg(debug_assertions)]
            if std::env::var_os("WEIRDWARE_SMOKE").is_some()
                && matches!(event.event(), tauri::webview::PageLoadEvent::Finished)
            {
                let starter = std::env::var("WEIRDWARE_SMOKE").unwrap();
                let starter = if starter == "chiare" {
                    "Chiare Rust"
                } else {
                    "Diretta Rust"
                };
                view.eval(include_str!("smoke.js").replace("Diretta Rust", starter))
                    .unwrap();
            }
            #[cfg(not(debug_assertions))]
            let _ = (view, event);
        })
        .setup(|app| {
            #[cfg(debug_assertions)]
            if env::var_os("WEIRDWARE_SMOKE").is_some() {
                app.manage(tempfile::tempdir()?);
                return Ok(());
            }
            let registry = app.path().app_data_dir()?.join("folders.json");
            if registry.is_file() {
                let mut map: std::collections::BTreeMap<String, projects::Project> =
                    serde_json::from_slice(&std::fs::read(registry)?)?;
                for p in map.values_mut() {
                    p.trusted = false;
                }
                *app.state::<projects::Projects>().0.lock().unwrap() = map;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            assistant::pair_assistant,
            assistant::assistant_reply,
            smoke_report,
            updates::check_update,
            updates::install_update,
            desktop::open_docs,
            desktop::install_cli,
            desktop::window_title,
            desktop::identify_aria,
            projects::inspect_project,
            projects::source_file,
            terminal::profiles,
            projects::open_project,
            projects::reveal_project,
            projects::archive::export_project,
            projects::save_project,
            projects::disk_files,
            projects::trust_project,
            terminal::terminal_open,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_close,
            serial::export_serial,
            serial::ports,
            serial::serial_open,
            serial::serial_close,
            serial::serial_send,
            tasks::task,
            tasks::cancel,
            tasks::circuit,
            git::git_action
        ])
        .run(tauri::generate_context!())
        .expect("Could not launch Weirdo");
}
