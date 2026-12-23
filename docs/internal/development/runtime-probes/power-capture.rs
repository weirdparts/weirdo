//! Receive-only startup capture across USB removal/re-enumeration.
use anyhow::{Result, ensure};
use clap::Parser;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    port: PathBuf,
    #[arg(long)]
    log: PathBuf,
}

fn connect(path: &Path, deadline: Instant) -> Result<Box<dyn serialport::SerialPort>> {
    loop {
        ensure!(
            Instant::now() < deadline,
            "USB serial connection did not become usable"
        );
        if path.exists()
            && let Ok(port) = weirdo::serial_port::open(&path.to_string_lossy(), 115200)
        {
            return Ok(port);
        }
        // macOS may publish the path before the bridge accepts control calls.
        // Close a failed handle and retry, without asserting either reset line.
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn main() -> Result<()> {
    let args = Args::parse();
    let mut log = File::options()
        .write(true)
        .create_new(true)
        .open(args.log)?;
    println!("Waiting for USB removal, then reconnection without BOOT.");
    let deadline = Instant::now() + Duration::from_secs(600);
    while args.port.exists() {
        ensure!(Instant::now() < deadline, "device was not removed");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("USB removed; waiting for device.");
    let mut port = connect(&args.port, deadline)?;
    println!("Connected; recording for 30 seconds.");
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let mut bytes = [0; 1024];
        match port.read(&mut bytes) {
            Ok(n) => {
                log.write_all(&bytes[..n])?;
                std::io::stdout().write_all(&bytes[..n])?;
                std::io::stdout().flush()?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                eprintln!(
                    "Serial capture interrupted: {e}; reconnecting within the capture deadline"
                );
                // Preserve captured bytes and report the gap. A completed
                // capture alone does not prove that no startup bytes were lost.
                drop(port);
                port = connect(&args.port, deadline)?;
            }
        }
    }
    log.sync_all()?;
    println!("Capture complete; port released.");
    Ok(())
}
