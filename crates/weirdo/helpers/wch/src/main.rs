//! Process boundary around the upstream GPL WCH ISP implementation.
//! Never retries a failed erase, program or option-byte write. The only
//! option-byte change is CH32X035C8T6 RST_MODE, after an explicit request
//! (`option-bytes --write`, or `flash --fix-reset-pin` for provisioning).
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, time::Duration};
mod option_bytes;
mod usb;
use option_bytes::{Delay, OptionBytes, PinMode, ResetPin};
use wchisp::{
    Command, Flashing, Transport,
    constants::{CFG_MASK_ALL, CFG_MASK_RDPR_USER_DATA_WPR},
};

/// CH32X035 parts this helper programs; all have 62 KiB of code flash.
const CHIPS: &[&str] = &["CH32X035G8U6", "CH32X035C8T6"];
const FLASH_SIZE: usize = 62 * 1024;
/// The only part whose RST pin (PA21) this helper changes.
const RESET_PIN_CHIP: &str = "CH32X035C8T6";
/// Exit status when the device's option bytes differ from the board's.
const MISMATCH: i32 = 3;
#[derive(Parser)]
struct Args {
    #[arg(long)]
    uid: Option<String>,
    /// Exact part the board definition selects, e.g. CH32X035C8T6.
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(CHIPS))]
    chip: Option<String>,
    /// Print one JSON line per step (device, option bytes) for station logs.
    #[arg(long)]
    report: bool,
    #[command(subcommand)]
    command: Operation,
}
#[derive(Subcommand)]
enum Operation {
    Count,
    Info,
    Flash {
        image: PathBuf,
        #[arg(long)]
        limit: usize,
        /// Refuse before erasing unless PA21 has this function.
        #[arg(long, value_enum)]
        reset_pin: Option<PinMode>,
        /// Write RST_MODE to --reset-pin first if it differs, then verify it.
        #[arg(long, requires = "reset_pin")]
        fix_reset_pin: bool,
        /// Refuse before erasing unless read and write protection are off.
        #[arg(long)]
        require_unprotected: bool,
        /// Erase all code flash, not only the image's pages, before programming.
        #[arg(long)]
        erase_all: bool,
    },
    /// Erase all application code flash (not the option bytes), then reset
    /// into the now-blank chip. Factory reset for provisioning and tests.
    Erase,
    /// Read and decode the option bytes; with --reset-pin, show the change;
    /// with --write, make it once and read it back.
    OptionBytes {
        #[arg(long, value_enum)]
        reset_pin: Option<PinMode>,
        /// RST filter for --reset-pin reset; default keeps the current one, else 128us.
        #[arg(long, value_enum, requires = "reset_pin")]
        reset_delay: Option<Delay>,
        #[arg(long, requires = "reset_pin")]
        write: bool,
    },
}
/// Shares the open ROM connection between upstream `Flashing` and the
/// option-byte commands, which `Flashing` does not expose.
struct Shared(Rc<RefCell<usb::Usb>>);
impl Transport for Shared {
    fn send_raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.borrow_mut().send_raw(bytes)
    }
    fn recv_raw(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        self.0.borrow_mut().recv_raw(timeout)
    }
}
fn read_config(usb: &RefCell<usb::Usb>) -> Result<OptionBytes> {
    read_config_raw(usb).and_then(|payload| OptionBytes::from_payload(&payload))
}
fn read_config_raw(usb: &RefCell<usb::Usb>) -> Result<Vec<u8>> {
    let response = usb
        .borrow_mut()
        .transfer(Command::read_config(CFG_MASK_ALL))?;
    Ok(response.payload().to_vec())
}
fn uid(device: &Flashing<'_>) -> String {
    device
        .chip_uid()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
type Selected = (Flashing<'static>, Rc<RefCell<usb::Usb>>);
fn select(expected: Option<&str>, chip: Option<&str>, report: bool) -> Result<Selected> {
    let devices = usb::devices()?;
    let count = devices.len();
    ensure!(count > 0, "no USB ISP device; enter the chip ROM loader");
    ensure!(
        expected.is_some() || count == 1,
        "multiple USB ISP devices; select --device with the chip UID, or connect only the intended board"
    );
    let mut selected = None;
    for info in devices {
        let usb = Rc::new(RefCell::new(usb::Usb::open(info)?));
        let device = Flashing::new_from_transport(Shared(usb.clone()))?;
        if expected.is_none_or(|expected| uid(&device).eq_ignore_ascii_case(expected)) {
            ensure!(selected.is_none(), "duplicate matching ISP UID");
            selected = Some((device, usb));
        }
    }
    let (device, usb) =
        selected.ok_or_else(|| anyhow::anyhow!("requested ISP UID is not connected"))?;
    let chip = chip.ok_or_else(|| anyhow::anyhow!("select --chip before opening the device"))?;
    if report {
        println!(
            "{}",
            serde_json::json!({"event": "device", "chip": device.chip.name, "uid": uid(&device), "flash_bytes": device.chip.flash_size})
        );
    }
    ensure!(
        device.chip.name == chip && device.chip.flash_size == FLASH_SIZE as u32,
        "expected {chip} with 62 KiB flash; detected {}. Check the board definition's chip",
        device.chip
    );
    Ok((device, usb))
}
fn erase_sectors(length: usize, limit: usize, minimum: u32) -> Result<u32> {
    ensure!(
        (8192..=FLASH_SIZE).contains(&limit) && limit.is_multiple_of(1024),
        "invalid application flash boundary"
    );
    ensure!(
        length > 0 && length <= limit,
        "image exceeds application flash boundary"
    );
    let sectors = (length.div_ceil(1024) as u32).max(minimum);
    ensure!(
        sectors as usize * 1024 <= limit,
        "ROM minimum erase would cross the application boundary"
    );
    Ok(sectors)
}
fn run() -> Result<()> {
    let args = Args::parse();
    // Read and bound the input before opening USB.
    let image = if let Operation::Flash { image, limit, .. } = &args.command {
        ensure!(
            fs::metadata(image)?.len() <= FLASH_SIZE as u64,
            "image exceeds physical flash"
        );
        let mut bytes = fs::read(image)?;
        erase_sectors(bytes.len(), *limit, 8)?;
        bytes.resize(bytes.len().next_multiple_of(8), 0xff);
        Some(bytes)
    } else {
        None
    };
    if matches!(args.command, Operation::Count) {
        println!("{}", usb::devices()?.len());
        return Ok(());
    }
    if matches!(args.command, Operation::Info) && args.uid.is_none() {
        let devices = usb::devices()?;
        if devices.len() > 1 {
            let mut found = Vec::new();
            for info in devices {
                let device = Flashing::new_from_transport(usb::Usb::open(info)?)?;
                found.push(serde_json::json!({"chip": device.chip.name, "uid": uid(&device), "flash_bytes": device.chip.flash_size}));
            }
            println!(
                "{}",
                serde_json::json!({"devices": found, "selection": "use --device UID before flashing"})
            );
            return Ok(());
        }
    }
    let (mut device, usb) = select(args.uid.as_deref(), args.chip.as_deref(), args.report)?;
    let identity = uid(&device);
    if let Operation::OptionBytes {
        reset_pin,
        reset_delay,
        write,
    } = args.command
    {
        return option_bytes(&device, &identity, &usb, reset_pin, reset_delay, write);
    }
    if let Operation::Erase = args.command {
        let sectors = device.chip.flash_size / 1024;
        eprintln!(
            "{} UID {}: erase all {} KiB of code flash",
            device.chip, identity, sectors
        );
        device.erase_code(sectors)?;
        let reset = device.reset().is_ok();
        println!(
            "{}",
            serde_json::json!({"chip": device.chip.name, "uid": identity, "erased_bytes": sectors * 1024, "reset_acknowledged": reset})
        );
        return Ok(());
    }
    if let Operation::Flash {
        limit,
        reset_pin,
        fix_reset_pin,
        require_unprotected,
        erase_all,
        ..
    } = args.command
    {
        let bytes = image.unwrap();
        if reset_pin.is_some() || require_unprotected || args.report {
            // Same open connection as the erase below: no other host can
            // change the option bytes in between.
            let options = read_config(&usb)?;
            if args.report {
                println!(
                    "{}",
                    serde_json::json!({"event": "option_bytes", "bytes": option_bytes::hex(&options.0)})
                );
            }
            if require_unprotected {
                options.expect_unprotected()?;
            }
            if let Some(mode) = reset_pin {
                ensure!(
                    device.chip.name == RESET_PIN_CHIP,
                    "PA21 option bytes are only defined for {RESET_PIN_CHIP}"
                );
                match options.expect(mode) {
                    Err(e) if fix_reset_pin && e.is::<option_bytes::Mismatch>() => {
                        let after =
                            options.with_reset_pin(target(mode, None, options.reset_pin())?)?;
                        eprintln!(
                            "{} UID {identity}: setting PA21 to {}",
                            device.chip,
                            after.reset_pin()
                        );
                        let written = write_config(&usb, &options, &after)?;
                        if args.report {
                            println!(
                                "{}",
                                serde_json::json!({"event": "option_bytes_written", "bytes": option_bytes::hex(&written.0)})
                            );
                        }
                    }
                    result => result?,
                }
            }
        }
        let sectors = if erase_all {
            device.chip.flash_size / 1024
        } else {
            erase_sectors(bytes.len(), limit, device.chip.min_erase_sector_number())?
        };
        eprintln!(
            "{} UID {}: erase {} bytes, program/verify {} bytes",
            device.chip,
            identity,
            sectors * 1024,
            bytes.len()
        );
        device.erase_code(sectors)?;
        device.flash(&bytes)?;
        device.verify(&bytes)?;
        // A disconnect during reset does not undo successful verification. Report
        // it separately; never reprogram or claim the application booted.
        let reset = device.reset().is_ok();
        println!(
            "{}",
            serde_json::json!({"chip": device.chip.name, "uid": identity, "verified": true, "reset_acknowledged": reset})
        );
    } else {
        println!(
            "{}",
            serde_json::json!({"chip": device.chip.name, "uid": identity, "flash_bytes": device.chip.flash_size})
        );
    }
    Ok(())
}
/// Read first; change only RST_MODE, only with `write`, once, then read back.
fn option_bytes(
    device: &Flashing<'_>,
    identity: &str,
    usb: &RefCell<usb::Usb>,
    reset_pin: Option<PinMode>,
    delay: Option<Delay>,
    write: bool,
) -> Result<()> {
    let payload = read_config_raw(usb)?;
    let before = OptionBytes::from_payload(&payload)?;
    // BTVER follows the option bytes; it identifies the ROM loader revision.
    let rom = payload
        .get(14..18)
        .map_or("unknown".into(), option_bytes::hex);
    println!("{} UID {identity}, ROM BTVER {rom}", device.chip);
    print!("{}", before.report());
    let Some(mode) = reset_pin else {
        return Ok(());
    };
    ensure!(
        device.chip.name == RESET_PIN_CHIP,
        "option-byte writes are only supported on {RESET_PIN_CHIP}, where RST_MODE selects PA21; detected {}",
        device.chip.name
    );
    let pin = target(mode, delay, before.reset_pin())?;
    let after = before.with_reset_pin(pin)?;
    if after == before {
        println!("PA21 is already {pin}; nothing to write");
        return Ok(());
    }
    println!("planned change (RDPR, DATA and WRPR are sent back unchanged):");
    print!("{}", option_bytes::diff(&before, &after));
    if !write {
        println!("not written: repeat with --write to apply");
        return Ok(());
    }
    write_config(usb, &before, &after)?;
    println!(
        "verified. PA21 becomes {pin} at the next reset; unplug and reconnect the board, then read the option bytes again"
    );
    Ok(())
}
/// PA21 function to write; a GPIO-to-RST change without a delay uses 128 us.
fn target(mode: PinMode, delay: Option<Delay>, current: ResetPin) -> Result<ResetPin> {
    Ok(match (mode, delay, current) {
        (PinMode::Gpio, Some(_), _) => {
            anyhow::bail!("--reset-delay applies only to --reset-pin reset")
        }
        (PinMode::Gpio, None, _) => ResetPin::Gpio,
        (PinMode::Reset, Some(delay), _) => ResetPin::Reset(delay),
        (PinMode::Reset, None, ResetPin::Reset(current)) => ResetPin::Reset(current),
        (PinMode::Reset, None, ResetPin::Gpio) => ResetPin::Reset(Delay::Us128),
    })
}
/// Write `after` once, read back and accept only an exact match.
fn write_config(
    usb: &RefCell<usb::Usb>,
    before: &OptionBytes,
    after: &OptionBytes,
) -> Result<OptionBytes> {
    let response = usb.borrow_mut().transfer(Command::write_config(
        CFG_MASK_RDPR_USER_DATA_WPR,
        after.0.to_vec(),
    ))?;
    let status = response.payload().first().copied();
    // Read back whatever the ROM accepted; never repeat the write.
    let readback = read_config(usb)?;
    println!("read back:");
    print!("{}", readback.report());
    if readback == *after {
        if status != Some(0) {
            println!("note: WRITE_CONFIG returned status {status:02x?}, but the read-back matches");
        }
        return Ok(readback);
    }
    if readback == *before {
        ensure!(
            status == Some(0),
            "the ROM rejected WRITE_CONFIG (status {status:02x?}) and still reports the previous option bytes. No retry was attempted"
        );
        anyhow::bail!(
            "the write was acknowledged but the ROM still reports the previous option bytes; it may report values loaded at reset. No retry was attempted: unplug and reconnect the board, then read them again before any further write"
        );
    }
    anyhow::bail!(
        "option bytes read back as {} instead of {}; no retry was attempted. Do not write again: power-cycle, read them, and use SWD (WCH-Link) recovery if they stay wrong",
        option_bytes::hex(&readback.0),
        option_bytes::hex(&after.0)
    )
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        let mismatch = error.downcast_ref::<option_bytes::Mismatch>().is_some();
        std::process::exit(if mismatch { MISMATCH } else { 1 });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn option_byte_writes_need_an_explicit_value_and_flag() {
        let parse = |args: &[&str]| {
            Args::try_parse_from([&["weirdo-wch", "--chip", "CH32X035C8T6"], args].concat())
        };
        assert!(parse(&["option-bytes"]).is_ok());
        assert!(parse(&["option-bytes", "--reset-pin", "gpio"]).is_ok());
        assert!(parse(&["option-bytes", "--write"]).is_err());
        assert!(parse(&["option-bytes", "--reset-delay", "1ms"]).is_err());
        assert!(parse(&["option-bytes", "--reset-pin", "input"]).is_err());
        assert!(parse(&["option-bytes", "--rdpr", "0"]).is_err());
        assert!(parse(&["flash", "x.bin", "--limit", "8192", "--reset-pin", "gpio"]).is_ok());
        assert!(
            parse(&[
                "flash",
                "x.bin",
                "--limit",
                "8192",
                "--require-unprotected",
                "--erase-all"
            ])
            .is_ok()
        );
        assert!(
            parse(&[
                "flash",
                "x.bin",
                "--limit",
                "8192",
                "--reset-pin",
                "reset",
                "--fix-reset-pin"
            ])
            .is_ok()
        );
        assert!(parse(&["flash", "x.bin", "--limit", "8192", "--fix-reset-pin"]).is_err());
        assert!(parse(&["erase", "--erase-all"]).is_err());
        assert!(
            Args::try_parse_from(["weirdo-wch", "--chip", "CH32X035C8T6", "--report", "erase"])
                .is_ok_and(|a| a.report)
        );
    }
    #[test]
    fn a_factory_gpio_pin_becomes_rst_with_the_128us_filter() {
        let reset = |current| target(PinMode::Reset, None, current).unwrap();
        assert_eq!(reset(ResetPin::Gpio), ResetPin::Reset(Delay::Us128));
        assert_eq!(
            reset(ResetPin::Reset(Delay::Ms12)),
            ResetPin::Reset(Delay::Ms12)
        );
        let factory = OptionBytes([
            0xa5, 0x5a, 0x1f, 0xe0, 0, 0xff, 0, 0xff, 0xff, 0xff, 0xff, 0xff,
        ]);
        let fixed = factory.with_reset_pin(reset(factory.reset_pin())).unwrap();
        assert_eq!(option_bytes::hex(&fixed.0), "a55a07f800ff00ffffffffff");
        assert!(target(PinMode::Gpio, Some(Delay::Ms1), ResetPin::Gpio).is_err());
    }
    #[test]
    fn erase_never_reaches_staged_update_or_calibration() {
        assert_eq!(erase_sectors(28 * 1024, 28 * 1024, 8).unwrap(), 28);
        assert_eq!(erase_sectors(1025, 28 * 1024, 8).unwrap(), 8);
        assert_eq!(erase_sectors(8193, 28 * 1024, 8).unwrap(), 9);
        for length in [0, 28 * 1024 + 1, usize::MAX] {
            assert!(erase_sectors(length, 28 * 1024, 8).is_err());
        }
        assert!(erase_sectors(1, 28 * 1024, 29).is_err());
        assert!(erase_sectors(1, 63 * 1024, 8).is_err());
    }
}
