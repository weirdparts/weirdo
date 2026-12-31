//! Diretta's resident USB loader. SWD is used only by explicit installation.
use super::{Link, ag32, ag32_flash::Flasher};
use crate::{
    project::{self, Project},
    serial,
    toolchain::Tools,
};
use anyhow::{Context, Result, bail, ensure};
use serialport::{SerialPortInfo, SerialPortType};
use std::{
    fs,
    thread::sleep,
    time::{Duration, Instant},
};
use weird_board_config::{ag32::*, fabric::IMAGE_BYTES};
use weird_flash_protocol::{
    MAX_DATA,
    diretta::{self as wire, Image, Packet},
};

fn exchange(link: &mut impl Link, packet: Packet<'_>) -> Result<()> {
    link.write_all(packet.encode(wire::REQUEST, &mut [0; wire::FRAME]))?;
    let mut bytes = [0; wire::OVERHEAD];
    let timeout = if packet.op == wire::ERASE { 20 } else { 4 };
    link.read_exact(&mut bytes, Duration::from_secs(timeout))?;
    let response =
        Packet::decode(wire::RESPONSE, &bytes).context("invalid USB loader reply or CRC")?;
    ensure!(
        response.seq == packet.seq && response.offset == ag32::DEVICE_ID,
        "wrong AG32 device or out-of-order USB reply"
    );
    match response.op {
        wire::OK => Ok(()),
        wire::INVALID if packet.op == wire::ERASE => bail!(
            "this loader does not support USB erase. Use `weirdo flash` to replace the saved program or update the loader"
        ),
        wire::STORAGE => bail!("Diretta could not erase, program or verify flash"),
        wire::VERIFY => bail!("Diretta readback failed, image was not committed"),
        status => bail!(
            "Diretta rejected USB request {} (status {status})",
            packet.seq
        ),
    }
}

fn hello(link: &mut impl Link) -> Result<()> {
    exchange(
        link,
        Packet {
            seq: 0,
            offset: 0,
            op: wire::HELLO,
            data: &[],
        },
    )
    .context("no valid Diretta USB loader handshake; no image was sent")
}

fn send(link: &mut impl Link, persistent: bool, program: &[u8], fabric: &[u8]) -> Result<()> {
    let max = if persistent {
        USB_RECORD - USB_APP
    } else {
        FABRIC_STAGE - SRAM_START
    };
    ensure!(
        !program.is_empty() && program.len() <= max as usize && program.len().is_multiple_of(4),
        "program does not fit the Diretta USB slot"
    );
    ensure!(
        fabric.is_empty() || fabric.len() == IMAGE_BYTES as usize,
        "wrong fabric length"
    );
    let record = Image::new(program, fabric).record();
    hello(link)?;
    exchange(
        link,
        Packet {
            seq: 1,
            offset: 0,
            op: if persistent { wire::FLASH } else { wire::RAM },
            data: &record,
        },
    )?;
    let total = program.len() + fabric.len();
    let mut progress = 16 * 1024;
    let mut seq = 2;
    let mut offset = 0;
    for data in program.chunks(MAX_DATA).chain(fabric.chunks(MAX_DATA)) {
        exchange(
            link,
            Packet {
                seq,
                offset,
                op: wire::DATA,
                data,
            },
        )
        .with_context(|| {
            format!("USB upload stopped at byte {offset}; double-tap RESET and retry")
        })?;
        seq += 1;
        offset += data.len() as u32;
        if persistent && offset >= progress {
            eprintln!("Wrote {offset} of {total} bytes to flash");
            progress += 16 * 1024;
        }
    }
    exchange(
        link,
        Packet {
            seq,
            offset,
            op: wire::FINISH,
            data: &[],
        },
    )
    .context("no confirmation of the final readback; reset and check the board")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Application,
    Loader,
}

// Previously shipped development loaders can still receive a production application.
// Validate the product and the DUB1 handshake even with the assigned VID/PID.
fn select_port<'a>(
    ports: &'a [SerialPortInfo],
    path: Option<&str>,
) -> Result<Option<(&'a str, Device)>> {
    let mut matching = ports.iter().filter_map(|port| {
        if path.is_some_and(|p| p != port.port_name) {
            return None;
        }
        let SerialPortType::UsbPort(usb) = &port.port_type else {
            return None;
        };
        if !matches!((usb.vid, usb.pid), (0x16d0, 0x1601) | (0x1209, 1)) {
            return None;
        }
        // Older firmware capitalizes the name.
        let device = match usb.product.as_deref()?.to_ascii_lowercase().as_str() {
            wire::PRODUCT => Device::Loader,
            "diretta" => Device::Application,
            _ => return None,
        };
        Some((port.port_name.as_str(), device))
    });
    let first = matching.next();
    ensure!(
        matching.next().is_none(),
        "multiple Diretta boards; select one with --port PATH"
    );
    Ok(first)
}

pub fn monitor(path: Option<&str>, baud: u32) -> Result<serial::Connection> {
    let ports = serial::ports()?;
    let Some((name, Device::Application)) = select_port(&ports, path)? else {
        bail!("no running Diretta application found. Flash the program first")
    };
    let mut link = serial::Connection::open(name, baud)?;
    link.port.write_data_terminal_ready(true)?;
    Ok(link)
}

fn touch(port: &str) -> Result<()> {
    let mut link = serial::Connection::open(port, 1200)?;
    link.port.write_data_terminal_ready(true)?;
    sleep(Duration::from_millis(50));
    link.port.write_data_terminal_ready(false)?;
    Ok(())
}

fn connect(path: Option<&str>) -> Result<serial::Connection> {
    let start = Instant::now();
    let mut request = None;
    let mut prompted = false;
    loop {
        let ports = serial::ports()?;
        let loader =
            match select_port(&ports, path)? {
                Some((port, Device::Loader)) => Some(port),
                Some((port, Device::Application)) => {
                    if request.is_none() {
                        eprintln!("Requesting Diretta Boot on {port} at 1200 baud");
                        request = Some(Instant::now());
                        if let Err(error) = touch(port) {
                            eprintln!("USB reset request on {port}: {error}");
                        }
                    }
                    None
                }
                // Explicit paths also work without USB metadata. Only try the
                // loader handshake in that case, never a 1200-baud request.
                None if request.is_none() => path.filter(|path| {
                    !ports.iter().any(|p| p.port_name == *path
                    && matches!(&p.port_type, SerialPortType::UsbPort(u) if u.product.is_some()))
                }),
                None => None,
            };
        if let Some(port) = loader
            && let Ok(link) = serial::Connection::open(port, 115200)
        {
            eprintln!("Checking USB loader on {port}");
            return Ok(link);
        }
        // A just-started app may still be enumerating. Give it time to
        // appear and respond before asking the user to intervene.
        if !prompted && request.unwrap_or(start).elapsed() > Duration::from_secs(2) {
            eprintln!(
                "Waiting for Diretta Boot over USB-C. If a program is running, press RESET twice within half a second."
            );
            prompted = true;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(20),
            "no Diretta Boot port opened; double-tap RESET, check the USB data cable, or use --port PATH"
        );
        sleep(Duration::from_millis(100));
    }
}

pub fn info(port: Option<&str>) -> Result<()> {
    hello(&mut connect(port)?)?;
    println!("Diretta USB loader v1, AG32 {:08x}", ag32::DEVICE_ID);
    Ok(())
}

fn erase_saved(link: &mut impl Link) -> Result<()> {
    hello(link)?;
    exchange(
        link,
        Packet {
            seq: 1,
            offset: 0,
            op: wire::ERASE,
            data: &[],
        },
    )
}

pub fn erase(port: Option<&str>) -> Result<()> {
    erase_saved(&mut connect(port)?)?;
    println!("Erased the saved program and circuit. Diretta is ready for a USB upload.");
    Ok(())
}

pub fn upload(port: Option<&str>, boot: &str, program: &[u8], fabric: Option<&[u8]>) -> Result<()> {
    ensure!(
        matches!(boot, BOOT_USB | BOOT_USB_SRAM),
        "expected a USB application"
    );
    let mut link = connect(port)?;
    let fabric = fabric.unwrap_or_default();
    send(&mut link, boot == BOOT_USB, program, fabric)?;
    let medium = if boot == BOOT_USB { "flash" } else { "SRAM" };
    println!(
        "Diretta verified {} program bytes and {} fabric bytes in {medium}.",
        program.len(),
        fabric.len()
    );
    Ok(())
}

/// The installed SDK pins the board and toolchain even when there is
/// no user project. Only the installer needs the private loader layout.
pub fn board_project() -> Result<Project> {
    let mut p = loader_project()?;
    p.config.boot = BOOT_USB_SRAM.into();
    p.config.fabric = None;
    p.config.manifest_path = None;
    p.config.bin = None;
    p.resolved = weird_board_config::resolve(&p.root, &p.config)?;
    Ok(p)
}

fn loader_project() -> Result<Project> {
    let root = crate::sdk::root()?.join("factory/diretta");
    let file =
        weird_board_config::ProjectFile::parse(&fs::read_to_string(root.join("weird.toml"))?)?;
    let (name, config) = file.select(Some("loader"))?;
    let resolved = weird_board_config::resolve(&root, &config)?;
    ensure!(
        resolved.boot == BOOT_LOADER,
        "expected a Diretta first-stage project"
    );
    Ok(Project {
        root,
        name,
        config,
        resolved,
    })
}

/// Always use the SDK's own loader and its matching private USB circuit.
/// No firmware or circuit from the user's current project is installed here.
pub fn bootloader(install: bool) -> Result<()> {
    let p = loader_project()?;
    let elf = project::build(&p, None)?;
    let loader = ag32::validate_path(&p.resolved, &elf)?;
    let tools = Tools::ensure(&p.root, &p.config.toolchain, p.config.framework, false)?;
    let fabric = ag32::fabric(&tools, &project::output(&p), &p.resolved)?
        .context("missing USB clock circuit")?;
    if !install {
        println!(
            "Built the Diretta USB loader. No hardware accessed. --install replaces existing firmware via SWD."
        );
        return Ok(());
    }
    let flasher = Flasher::connect(&tools)?;
    ensure!(
        flasher.boots_from_flash()?,
        "BOOT0 is high; Diretta cannot start the loader. Nothing was written."
    );
    eprintln!("Replacing the installed firmware with the Diretta USB loader");
    flasher.erase(FLASH_START, LOADER_FABRIC - FLASH_START)?;
    flasher.erase(USB_RECORD, FLASH_SECTOR)?;
    flasher.erase(LOADER_FABRIC, fabric.bytes.len() as u32)?;
    flasher.write(LOADER_FABRIC, &fabric.bytes)?;
    flasher.write(FLASH_START, &loader)?;
    flasher.restart()?;
    println!(
        "Loader and USB circuit verified over SWD. Power-cycle and check USB with `weirdo info` in a USB project."
    );
    Ok(())
}

#[cfg(test)]
mod tests;
