use crate::{Error, bundle, cli};
use anyhow::{Context, ensure};
use std::{env, fs, io::Write};
use tauri::{
    AppHandle, Manager, Wry,
    menu::{
        AboutMetadata, HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem, Submenu,
        WINDOW_SUBMENU_ID,
    },
};

// The page also handles most of these keys. On macOS the menu consumes them
// first. Elsewhere both can fire, so toggles only show a shortcut on macOS.
const TOGGLES: bool = cfg!(target_os = "macos");

pub fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let item = |id: &str, title: &str, key: Option<&str>| {
        MenuItem::with_id(app, format!("ww-{id}"), title, true, key)
    };
    let line = || PredefinedMenuItem::separator(app);
    let settings = item("settings", "Settings…", Some("CmdOrCtrl+,"))?;
    let updates = item("updates", "Check for Updates…", None)?;
    let install = item("install", "Install weirdo Command…", None)?;
    let about = PredefinedMenuItem::about(
        app,
        None,
        Some(AboutMetadata {
            version: Some(app.package_info().version.to_string()),
            website: Some("https://docs.weirdware.net/".into()),
            ..Default::default()
        }),
    )?;

    let menu = Menu::new(app)?;
    #[cfg(target_os = "macos")]
    menu.append(&Submenu::with_items(
        app,
        "Weirdo",
        true,
        &[
            &about,
            &updates,
            &line()?,
            &settings,
            &install,
            &line()?,
            &PredefinedMenuItem::services(app, None)?,
            &line()?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &line()?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?)?;

    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &item("new", "New Project…", Some("CmdOrCtrl+Shift+N"))?,
            &item("open", "Open Folder…", Some("CmdOrCtrl+O"))?,
            &line()?,
            &item("save", "Save", Some("CmdOrCtrl+S"))?,
            &item("waves", "Open Waves…", None)?,
            &item("export", "Export ZIP…", None)?,
            &item("history", "Local History", None)?,
            &line()?,
            &item("reveal", "Show Project Folder", None)?,
            &item("welcome", "Show Welcome", None)?,
            &line()?,
            &item("close", "Close Editor", Some("CmdOrCtrl+W"))?,
        ],
    )?;
    #[cfg(not(target_os = "macos"))]
    file.append_items(&[
        &line()?,
        &settings,
        &install,
        &line()?,
        &PredefinedMenuItem::quit(app, None)?,
    ])?;
    menu.append(&file)?;

    menu.append(&Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &line()?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
            &line()?,
            &item("search", "Find in Files", Some("CmdOrCtrl+Shift+F"))?,
        ],
    )?)?;

    menu.append(&Submenu::with_items(
        app,
        "View",
        true,
        &[
            &item("palette", "Command Palette…", Some("CmdOrCtrl+Shift+P"))?,
            &line()?,
            &item("explorer", "Explorer", Some("CmdOrCtrl+Shift+E"))?,
            &item("source", "Source Control", Some("Ctrl+Shift+G"))?,
            &item("assistant", "Assistant", None)?,
            &line()?,
            &item("output", "Output", None)?,
            &item("problems", "Problems", Some("CmdOrCtrl+Shift+M"))?,
            &item("terminal", "Terminal", Some("Ctrl+`"))?,
            &line()?,
            &item(
                "sidebar",
                "Toggle Side Bar",
                TOGGLES.then_some("CmdOrCtrl+B"),
            )?,
            &item("panel", "Toggle Panel", TOGGLES.then_some("CmdOrCtrl+J"))?,
            &line()?,
            &PredefinedMenuItem::fullscreen(app, None)?,
        ],
    )?)?;

    menu.append(&Submenu::with_items(
        app,
        "Board",
        true,
        &[
            &item("build", "Build", Some("CmdOrCtrl+Shift+B"))?,
            &item("simulate", "Simulate Circuit", None)?,
            &item("prove", "Prove Assertions", None)?,
            &item("cancel", "Cancel Build", None)?,
            &line()?,
            &item("upload", "Review Upload…", Some("CmdOrCtrl+Shift+U"))?,
            &item("serial", "Serial Monitor", None)?,
            &line()?,
            &item("pinout", "Pinout", None)?,
        ],
    )?)?;

    menu.append(&Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &line()?,
            &item("close-window", "Close Window", Some("CmdOrCtrl+Shift+W"))?,
        ],
    )?)?;

    let help = Submenu::with_id_and_items(
        app,
        HELP_SUBMENU_ID,
        "Help",
        true,
        &[
            &item("docs", "Weirdo Documentation", None)?,
            &item("shortcuts", "Keyboard Shortcuts", None)?,
        ],
    )?;
    #[cfg(not(target_os = "macos"))]
    help.append_items(&[&line()?, &updates, &about])?;
    menu.append(&help)?;
    Ok(menu)
}
pub fn on_menu(app: &AppHandle, event: tauri::menu::MenuEvent) {
    let Some(id) = event.id().as_ref().strip_prefix("ww-") else {
        return;
    };
    let Some(view) = app.get_webview_window("main") else {
        return;
    };
    match id {
        "docs" => {
            let _ = open_in_system("https://docs.weirdware.net/");
        }
        "close-window" => {
            let _ = view.close();
        }
        _ => {
            let _ = view.eval(format!(
                "window.dispatchEvent(new CustomEvent('desktop-command',{{detail:{}}}))",
                serde_json::json!(id)
            ));
        }
    }
}

#[tauri::command]
pub fn window_title(window: tauri::WebviewWindow, title: String) -> Result<(), Error> {
    Ok(window.set_title(&title)?)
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
