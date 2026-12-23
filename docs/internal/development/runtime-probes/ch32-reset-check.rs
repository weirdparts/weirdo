//! Opt-in timing probe for CH32 USB applications that reset themselves.
//!
//! Usage: weird-ch32-reset-check PORT STEP...
//!   send:TEXT   write TEXT to the CDC port
//!   read:SECS   print received lines with host timestamps
//!   reset:SECS  wait up to SECS for the port to disconnect, report the elapsed
//!               time since the last send, then wait for it to return and reopen
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

fn open(path: &str) -> Result<Box<dyn serialport::SerialPort>> {
    let mut port = serialport::new(path, 115200)
        .timeout(Duration::from_millis(50))
        .open()
        .with_context(|| format!("opening {path}"))?;
    port.write_data_terminal_ready(true)?;
    Ok(port)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, steps) = args
        .split_first()
        .context("usage: weird-ch32-reset-check PORT STEP...")?;
    let start = Instant::now();
    let mut sent = start;
    let mut port = open(path)?;
    let mut pending = Vec::new();
    for step in steps {
        let (kind, value) = step.split_once(':').context("step must be KIND:VALUE")?;
        match kind {
            "send" => {
                port.write_all(value.as_bytes())?;
                port.flush()?;
                sent = Instant::now();
                println!("[{:>8} ms] sent {value:?}", start.elapsed().as_millis());
            }
            "read" | "reset" => {
                let limit = Duration::from_secs_f64(value.parse()?);
                let began = Instant::now();
                let mut byte = [0];
                let disconnected = loop {
                    if began.elapsed() > limit {
                        break false;
                    }
                    match port.read(&mut byte) {
                        Ok(0) => break true,
                        Ok(_) if byte[0] == b'\n' => {
                            let line = String::from_utf8_lossy(&pending);
                            println!(
                                "[{:>8} ms] {}",
                                start.elapsed().as_millis(),
                                line.trim_end()
                            );
                            pending.clear();
                        }
                        Ok(_) => pending.push(byte[0]),
                        Err(e) if e.kind() == ErrorKind::TimedOut => {}
                        Err(_) => break true,
                    }
                };
                if kind == "read" {
                    if disconnected {
                        bail!("port disconnected during read");
                    }
                    continue;
                }
                if !disconnected {
                    bail!("no disconnect within {value} s");
                }
                println!(
                    "[{:>8} ms] disconnected {} ms after the last send",
                    start.elapsed().as_millis(),
                    sent.elapsed().as_millis()
                );
                drop(port);
                pending.clear();
                let back = Instant::now();
                port = loop {
                    std::thread::sleep(Duration::from_millis(100));
                    if let Ok(port) = open(path) {
                        break port;
                    }
                    if back.elapsed() > Duration::from_secs(15) {
                        bail!("port did not return within 15 s");
                    }
                };
                println!(
                    "[{:>8} ms] reopened after {} ms",
                    start.elapsed().as_millis(),
                    back.elapsed().as_millis()
                );
            }
            _ => bail!("unknown step {step}"),
        }
    }
    Ok(())
}
