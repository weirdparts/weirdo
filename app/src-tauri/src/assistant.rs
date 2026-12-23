//! A single local stdio peer per pairing. The workbench owns all permissions.
use crate::{Error, projects::Projects};
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{State, ipc::Channel};

#[derive(Default)]
pub struct Pairing(Mutex<Option<Arc<Session>>>);
struct Session {
    key: String,
    revoked: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}
impl Session {
    fn close(&self) {
        self.revoked.store(true, Ordering::Release);
        if let Some(stream) = self.socket.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
    fn accept(&self, listener: TcpListener, output: Channel<String>) -> Result<()> {
        listener.set_nonblocking(true)?;
        let expires = Instant::now() + Duration::from_secs(300);
        while !self.revoked.load(Ordering::Acquire) && Instant::now() < expires {
            let (mut stream, _) = match listener.accept() {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut hello = [0; 65];
            if stream.read_exact(&mut hello).is_err()
                || hello[64] != b'\n'
                || hello[..64] != *self.key.as_bytes()
            {
                continue;
            }
            drop(listener);
            stream.set_read_timeout(None)?;
            stream.set_write_timeout(Some(Duration::from_secs(3)))?;
            {
                let mut socket = self.socket.lock().unwrap();
                ensure!(!self.revoked.load(Ordering::Acquire), "Pairing revoked");
                *socket = Some(stream.try_clone()?);
            }
            let mut reader = BufReader::new(stream);
            while !self.revoked.load(Ordering::Acquire) {
                let mut line = String::new();
                let len = reader.by_ref().take(256 * 1024).read_line(&mut line)?;
                if len == 0 || !line.ends_with('\n') {
                    break;
                }
                output.send(line)?;
            }
            break;
        }
        Ok(())
    }
}
#[tauri::command]
pub fn pair_assistant(
    id: String,
    projects: State<Projects>,
    pair: State<Pairing>,
    output: Channel<String>,
) -> Result<(String, String), Error> {
    projects.get(&id, true)?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Unable to create pairing"))?;
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let secret = format!("{}.{}", listener.local_addr()?.port(), key);
    let exe = std::env::current_exe()?
        .with_file_name(format!("weirdware-mcp{}", std::env::consts::EXE_SUFFIX));
    let session = Arc::new(Session {
        key,
        revoked: AtomicBool::new(false),
        socket: Mutex::new(None),
    });
    if let Some(old) = pair.0.lock().unwrap().replace(session.clone()) {
        old.close();
    }
    let weak = Arc::downgrade(&session);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3600));
        if let Some(s) = weak.upgrade() {
            s.close();
        }
    });
    std::thread::spawn(move || {
        let _ = session.accept(listener, output.clone());
        session.close();
        let _ = output.send(String::new());
    });
    Ok((secret, exe.to_string_lossy().into_owned()))
}
#[tauri::command]
pub fn assistant_reply(
    pair: State<Pairing>,
    key: String,
    line: Option<String>,
) -> Result<(), Error> {
    let mut active = pair.0.lock().unwrap();
    let session = active
        .as_ref()
        .filter(|s| s.key == key)
        .context("Pairing expired")?;
    if let Some(line) = line {
        let mut socket = session.socket.lock().unwrap();
        let stream = socket.as_mut().context("Assistant disconnected")?;
        writeln!(stream, "{line}")?;
    } else {
        session.close();
        *active = None;
    }
    Ok(())
}
