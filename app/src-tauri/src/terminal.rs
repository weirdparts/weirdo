use crate::{Error, projects::Projects, tools_path};
use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    collections::HashMap,
    io::{Read, Write},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
use tauri::{AppHandle, State, ipc::Channel};

#[tauri::command]
pub fn profiles() -> Vec<String> {
    let mut names = vec!["Default".to_owned()];
    #[cfg(unix)]
    for path in [
        "/bin/zsh",
        "/bin/bash",
        "/bin/sh",
        "/usr/bin/fish",
        "/opt/homebrew/bin/fish",
        "/usr/local/bin/fish",
    ] {
        if std::path::Path::new(path).is_file() {
            names.push(path.into());
        }
    }
    #[cfg(windows)]
    names.extend(["powershell.exe".to_string(), "cmd.exe".to_string()]);
    names
}
struct Session {
    pty: Box<dyn MasterPty + Send>,
    input: Box<dyn Write + Send>,
    kill: Box<dyn ChildKiller + Send + Sync>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.kill.kill();
    }
}
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<u32, Session>>);
fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 1000),
        rows: rows.clamp(1, 500),
        ..Default::default()
    }
}
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Named IPC arguments include injected Tauri state"
)]
pub async fn terminal_open(
    app: AppHandle,
    projects: State<'_, Projects>,
    sessions: State<'_, Sessions>,
    id: String,
    cols: u16,
    rows: u16,
    profile: Option<String>,
    output: Channel<Vec<u8>>,
) -> Result<u32, Error> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let project = projects.get(&id, true)?;
    let pair = native_pty_system().openpty(size(cols, rows))?;
    #[cfg(unix)]
    let mut command =
        CommandBuilder::new(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
    #[cfg(windows)]
    let mut command = CommandBuilder::new("powershell.exe");
    if let Some(profile) = profile.filter(|s| s != "Default") {
        if !profiles().contains(&profile) {
            return Err(anyhow::anyhow!("Unknown shell profile").into());
        }
        command = CommandBuilder::new(profile);
    }
    command.cwd(project.root);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("PATH", tools_path(&app)?);
    command.env("WEIRDO_BUNDLE", crate::bundle(&app)?);
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let session = Session {
        input: pair.master.take_writer()?,
        pty: pair.master,
        kill: child.clone_killer(),
    };
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    sessions.0.lock().unwrap().insert(key, session);
    // ConPTY keeps the reader open until the master is released. Reap the
    // child independently, so closing a Windows shell can signal EOF.
    let owner = app;
    std::thread::spawn(move || {
        let _ = child.wait();
        use tauri::Manager;
        owner.state::<Sessions>().0.lock().unwrap().remove(&key);
    });
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || output.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
        let _ = output.send(vec![]);
    });
    Ok(key)
}
#[tauri::command]
pub fn terminal_write(sessions: State<Sessions>, key: u32, data: String) -> Result<(), Error> {
    sessions
        .0
        .lock()
        .unwrap()
        .get_mut(&key)
        .context("Terminal exited")?
        .input
        .write_all(data.as_bytes())?;
    Ok(())
}
#[tauri::command]
pub fn terminal_resize(
    sessions: State<Sessions>,
    key: u32,
    cols: u16,
    rows: u16,
) -> Result<(), Error> {
    sessions
        .0
        .lock()
        .unwrap()
        .get(&key)
        .context("Terminal exited")?
        .pty
        .resize(size(cols, rows))?;
    Ok(())
}
#[tauri::command]
pub fn terminal_close(sessions: State<Sessions>, key: u32) {
    sessions.0.lock().unwrap().remove(&key);
}

#[test]
fn interactive_shell() -> Result<()> {
    let p = native_pty_system().openpty(size(80, 24))?;
    #[cfg(unix)]
    let cmd = {
        let mut c = CommandBuilder::new("/bin/sh");
        c.args(["-c", "read word; echo result-$word"]);
        c
    };
    #[cfg(windows)]
    let cmd = {
        let mut c = CommandBuilder::new("cmd.exe");
        c.args(["/d", "/c", "echo result-weirdo-pty-test"]);
        c
    };
    let mut child = p.slave.spawn_command(cmd)?;
    drop(p.slave);
    p.master.resize(size(90, 25))?;
    let mut read = p.master.try_clone_reader()?;
    let mut write = p.master.take_writer()?;
    #[cfg(unix)]
    write.write_all(b"weirdo-pty-test\r")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut all = String::new();
        #[cfg(windows)]
        let mut replied = false;
        let mut buf = [0; 1024];
        while let Ok(n) = read.read(&mut buf) {
            if n == 0 {
                break;
            }
            all.push_str(&String::from_utf8_lossy(&buf[..n]));
            // ConPTY requests the initial cursor position before starting cmd.
            // In the app Ghostty answers this, but this test has no renderer.
            #[cfg(windows)]
            if !replied && all.contains("\x1b[6n") {
                write.write_all(b"\x1b[1;1R").unwrap();
                replied = true;
            }
        }
        let _ = tx.send(all);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while child.try_wait()?.is_none() {
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            anyhow::bail!("Shell did not exit");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(child.wait()?.success());
    #[cfg(unix)]
    drop(write);
    drop(p.master);
    let all = rx.recv_timeout(std::time::Duration::from_secs(10))?;
    assert!(all.contains("result-weirdo-pty-test"));
    Ok(())
}
