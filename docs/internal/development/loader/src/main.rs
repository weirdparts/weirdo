use weirdo::psram::{pack, upload};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::{Duration, Instant},
};
use weird_app_image::{HEADER_LEN, Header};
use weird_board_config::Resolved;

#[derive(Parser)]
#[command(about = "Internal PSRAM loader development; no flash operations")]
struct Args {
    /// Resolved TOML from `weirdo board config`.
    #[arg(long)]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Package a PSRAM ELF; refuses an existing output.
    Pack { elf: PathBuf, output: PathBuf },
    /// Validate the full header and payload without hardware.
    Check { image: PathBuf },
    /// Attach to the internal SRAM loader, upload a checked image and capture output.
    Upload {
        image: PathBuf,
        #[arg(long)]
        port: String,
        #[arg(long, default_value_t = 20, value_parser=clap::value_parser!(u64).range(1..=600))]
        seconds: u64,
        #[arg(long)]
        log: PathBuf,
    },
}
fn read_image(path: &std::path::Path, policy: weird_app_image::Policy) -> Result<Vec<u8>> {
    ensure!(
        fs::metadata(path)?.len() <= 8 * 1024 * 1024 + HEADER_LEN as u64,
        "image too large"
    );
    let bytes = fs::read(path)?;
    let raw: &[u8; HEADER_LEN] = bytes
        .get(..HEADER_LEN)
        .context("truncated header")?
        .try_into()?;
    let layout = Header::decode(raw, policy).map_err(|e| anyhow::anyhow!("header: {e:?}"))?;
    layout
        .verify(&bytes[HEADER_LEN..])
        .map_err(|e| anyhow::anyhow!("payload: {e:?}"))?;
    Ok(bytes)
}
fn main() -> Result<()> {
    let args = Args::parse();
    let config: Resolved = toml::from_str(&fs::read_to_string(&args.config)?)?;
    let policy = pack::policy(&config)?;
    match args.command {
        Command::Pack { elf, output } => {
            ensure!(
                fs::metadata(&elf)?.len() <= 32 * 1024 * 1024,
                "ELF exceeds development input limit"
            );
            let image = pack::pack(&fs::read(&elf)?, &config)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&output)?;
            file.write_all(&image)?;
            file.sync_all()?;
            println!("Packed {} bytes: {}", image.len(), output.display());
        }
        Command::Check { image } => {
            let bytes = read_image(&image, policy)?;
            println!("Valid: {} bytes", bytes.len());
        }
        Command::Upload {
            image,
            port,
            seconds,
            log,
        } => {
            let bytes = read_image(&image, policy)?;
            let mut capture = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(log)?;
            let mut port = serialport::new(port, config.board.console.baud)
                .timeout(Duration::from_millis(100))
                .dtr_on_open(false)
                .flow_control(serialport::FlowControl::None)
                .open()?;
            port.write_data_terminal_ready(false)?;
            port.write_request_to_send(false)?;
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut line = Vec::new();
            loop {
                ensure!(
                    Instant::now() < deadline,
                    "no SRAM loader banner; upload ram-loader with weirdo first"
                );
                let mut byte = [0];
                match port.read(&mut byte) {
                    Ok(1) => {
                        line.push(byte[0]);
                        if byte[0] == b'\n' {
                            if line == b"RAM READY WAPP1\r\n" {
                                break;
                            }
                            line.clear();
                        }
                        ensure!(line.len() <= 256, "unexpected loader banner");
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(e) => return Err(e.into()),
                }
            }
            port.set_timeout(Duration::from_secs(10))?;
            upload::send(&mut *port, &bytes)?;
            println!(
                "Verified and handed off {} application bytes",
                bytes.len() - HEADER_LEN
            );
            port.set_timeout(Duration::from_millis(100))?;
            let deadline = Instant::now() + Duration::from_secs(seconds);
            let mut buffer = [0; 1024];
            while Instant::now() < deadline {
                match port.read(&mut buffer) {
                    Ok(count) => {
                        capture.write_all(&buffer[..count])?;
                        std::io::stdout().write_all(&buffer[..count])?;
                        std::io::stdout().flush()?;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(e) => return Err(e.into()),
                }
            }
            capture.sync_all()?;
        }
    }
    Ok(())
}
