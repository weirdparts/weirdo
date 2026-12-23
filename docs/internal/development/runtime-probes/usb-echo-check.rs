//! Opt-in hardware check for the CH32 USB echo bring-up application.
use std::io::{Read, Write};
use std::time::Duration;

use anyhow::{Context, Result, ensure};

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("usage: weird-usb-echo-check PORT")?;
    for cycle in 0..3 {
        let mut port = serialport::new(&path, 115200)
            .timeout(Duration::from_secs(3))
            .open()?;
        port.write_data_terminal_ready(true)?;
        for size in [1, 63, 64, 65, 127, 128, 129, 1024, 4096] {
            let sent: Vec<u8> = (0..size).map(|i| ((i * 37 + cycle) % 256) as u8).collect();
            port.write_all(&sent)?;
            port.flush()?;
            let mut received = vec![0; size];
            port.read_exact(&mut received)
                .with_context(|| format!("cycle {cycle}, {size}-byte echo"))?;
            ensure!(sent == received, "cycle {cycle}, {size}-byte echo mismatch");
            println!("cycle {cycle}: {size} bytes matched");
        }
    }
    println!("PASS: binary echo, USB packet boundaries and three port reopen cycles");
    Ok(())
}
