//! CH32 internal-flash images and the isolated upstream USB ISP process.
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
mod image;
pub use image::image;

pub fn count(helper: &Path) -> Result<usize> {
    let output = Command::new(helper).arg("count").output()?;
    ensure!(
        output.status.success(),
        "WCH USB enumeration failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)?
        .trim()
        .parse()
        .context("invalid WCH helper count")
}

/// Application USB CDC and ROM ISP have different USB identities. Never open
/// an arbitrary serial port at 1200 baud, or confuse an already-present ROM
/// device with the application selected by --port.
pub fn enter(
    helper: &Path,
    board: &weird_board_config::Board,
    port: Option<&str>,
    initiate: bool,
) -> Result<()> {
    if !initiate {
        // The ROM leaves ISP after about 10 s without host activity, so wait
        // for it here rather than asking the user to race the command.
        if count(helper)? == 0 {
            eprintln!(
                "Waiting up to {}s for USB ISP: enter the ROM loader now (on boards with a BOOT button, hold it while connecting USB)",
                MANUAL_ENTRY_WAIT.as_secs()
            );
            ensure!(
                wait_for_isp_for(helper, MANUAL_ENTRY_WAIT)?,
                "no USB ISP device appeared; no flash writes attempted"
            );
        }
        return Ok(());
    }
    ensure!(
        board.upload.reset.as_deref() == Some("usb-cdc-1200"),
        "automatic entry is not configured; enter USB ISP through your board's independent recovery method"
    );
    ensure!(
        count(helper)? == 0,
        "an ISP device is already connected; omit --initiate and select --device UID, or disconnect other ISP boards"
    );
    let port = port.context("1200-baud entry requires the application serial port")?;
    let ports = crate::serial::ports()?;
    let usb = ports
        .iter()
        .find_map(|p| match &p.port_type {
            serialport::SerialPortType::UsbPort(u)
                if p.port_name == port && application(board, u) =>
            {
                Some(u)
            }
            _ => None,
        })
        .context("selected port does not match the board's application USB identity")?;
    request_isp(port)?;
    if wait_for_isp(helper)? {
        return Ok(());
    }
    // An idle CDC function was once found unresponsive while still enumerated;
    // a host-side bus reset of that exact device restored it. Retry once.
    eprintln!("USB ISP did not appear; resetting the application USB device and retrying once");
    if reset_application(usb)? && wait_for_port(port, usb) {
        request_isp(port)?;
        if wait_for_isp(helper)? {
            return Ok(());
        }
    }
    anyhow::bail!(
        "USB ISP did not enumerate; no flash writes attempted. The 1200-baud trigger requires working application firmware; use independent recovery if needed"
    )
}

// Recognize the preview firmware only for the catalog Chiare. Never
// treat the shared development VID/PID alone as a board identity.
pub fn application(board: &weird_board_config::Board, u: &serialport::UsbPortInfo) -> bool {
    if (Some(u.vid), Some(u.pid)) == (board.upload.vid, board.upload.pid) {
        return board
            .usb
            .as_ref()
            .filter(|v| (v.vid, v.pid) == (u.vid, u.pid))
            .and_then(|v| v.product.as_deref())
            .is_none_or(|name| u.product.as_deref() == Some(name));
    }
    board.id == "chiare"
        && (board.upload.vid, board.upload.pid) == (Some(0x16d0), Some(0x1600))
        && (u.vid, u.pid) == (0x1209, 1)
        && u.product.as_deref() == Some("Chiare")
}

fn request_isp(port: &str) -> Result<()> {
    eprintln!("Requesting USB ISP through {port} at 1200 baud");
    let mut port = serialport::new(port, 1200)
        .timeout(Duration::from_millis(250))
        .open()?;
    port.write_data_terminal_ready(false)?;
    std::thread::sleep(Duration::from_millis(100));
    Ok(())
}

/// How long a command without --initiate waits for manual ROM entry.
const MANUAL_ENTRY_WAIT: Duration = Duration::from_secs(60);

fn wait_for_isp(helper: &Path) -> Result<bool> {
    wait_for_isp_for(helper, Duration::from_secs(8))
}

fn wait_for_isp_for(helper: &Path, limit: Duration) -> Result<bool> {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        match count(helper)? {
            0 => std::thread::sleep(Duration::from_millis(100)),
            1 => return Ok(true),
            _ => anyhow::bail!("multiple ISP devices appeared; select the intended chip UID"),
        }
    }
    Ok(false)
}

/// Bus-reset only the application device with this board's VID/PID and the
/// selected port's USB serial number. Never touches ISP or other devices.
fn reset_application(usb: &serialport::UsbPortInfo) -> Result<bool> {
    use nusb::MaybeFuture;
    let Some(serial) = usb.serial_number.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let mut matches = nusb::list_devices().wait()?.filter(|d| {
        d.vendor_id() == usb.vid && d.product_id() == usb.pid && d.serial_number() == Some(serial)
    });
    let (Some(device), None) = (matches.next(), matches.next()) else {
        return Ok(false);
    };
    let Ok(device) = device.open().wait() else {
        return Ok(false);
    };
    Ok(device.reset().wait().is_ok())
}

fn wait_for_port(port: &str, usb: &serialport::UsbPortInfo) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    std::thread::sleep(Duration::from_millis(500));
    while Instant::now() < deadline {
        if crate::serial::ports().is_ok_and(|ports| {
            ports.iter().any(|p| {
                p.port_name == port
                    && matches!(&p.port_type, serialport::SerialPortType::UsbPort(u) if u==usb)
            })
        }) {
            // Let the host CDC driver finish attaching before reopening.
            std::thread::sleep(Duration::from_millis(500));
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Report the ISP device; a selected or single device must be `chip`.
pub fn info(helper: &Path, chip: &str, uid: Option<&str>) -> Result<()> {
    let mut command = Command::new(helper);
    command.args(["--chip", &chip.to_ascii_uppercase()]);
    if let Some(uid) = uid {
        command.args(["--uid", uid]);
    }
    ensure!(
        command.arg("info").status()?.success(),
        "CH32 ISP query failed"
    );
    Ok(())
}
/// Helper exit status: the device's option bytes differ from the board's.
const OPTION_BYTES_MISMATCH: i32 = 3;

/// Program a checked image. The helper refuses a device that is not the
/// board's chip and, when the board declares `[option_bytes]`, a device whose
/// PA21 function differs, before erasing anything.
pub fn flash(
    helper: &Path,
    board: &weird_board_config::Board,
    uid: Option<&str>,
    bytes: &[u8],
    limit: u32,
) -> Result<()> {
    let file = image_file(bytes)?;
    let mut command = flash_command(helper, board, uid, file.path(), limit);
    let expected = board.option_bytes.as_ref().map(|o| o.reset_pin.as_str());
    if let Some(pin) = expected {
        command.args(["--reset-pin", pin]);
    }
    let status = command.status()?;
    if let (Some(pin), Some(OPTION_BYTES_MISMATCH)) = (expected, status.code()) {
        anyhow::bail!("{}", option_bytes_fix(pin, uid));
    }
    ensure!(
        status.success(),
        "CH32 programming failed; do not assume the application is intact. No write retry was attempted"
    );
    Ok(())
}

/// The checked image in a temporary file for the helper.
pub fn image_file(bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(file)
}

/// `helper --chip CHIP [--uid UID] flash IMAGE --limit N`; callers add checks.
pub fn flash_command(
    helper: &Path,
    board: &weird_board_config::Board,
    uid: Option<&str>,
    image: &Path,
    limit: u32,
) -> Command {
    let mut command = Command::new(helper);
    command.args(["--chip", &board.chip.to_ascii_uppercase()]);
    if let Some(uid) = uid {
        command.args(["--uid", uid]);
    }
    command
        .arg("flash")
        .arg(image)
        .arg("--limit")
        .arg(limit.to_string());
    command
}

/// Erase all code flash and reset. The board stays silent until its next
/// power-up, when the ROM offers USB ISP for about 10 seconds.
pub fn erase(helper: &Path, chip: &str, uid: Option<&str>) -> Result<()> {
    let mut command = Command::new(helper);
    command.args(["--chip", &chip.to_ascii_uppercase()]);
    if let Some(uid) = uid {
        command.args(["--uid", uid]);
    }
    ensure!(
        command.arg("erase").status()?.success(),
        "CH32 erase failed; the flash may be partly erased. No retry was attempted"
    );
    Ok(())
}

fn option_bytes_fix(pin: &str, uid: Option<&str>) -> String {
    let device = uid.map_or(String::new(), |uid| format!("--device {uid} "));
    format!(
        "the device's option bytes do not match the board definition's [option_bytes] reset_pin = \"{pin}\"; nothing was erased or programmed. Review the change with `weirdo {device}option-bytes --reset-pin {pin}`, apply it with `--write`, unplug and reconnect the board, then flash again"
    )
}

/// Refuse an option-byte change the board definition does not describe,
/// before any USB access. Restoring PA21 to RST is always allowed.
pub fn option_bytes_request(
    board: &weird_board_config::Board,
    reset_pin: Option<&str>,
) -> Result<()> {
    let Some(pin) = reset_pin else {
        return Ok(());
    };
    ensure!(
        board.chip == "ch32x035c8t6",
        "option-byte writes are only supported on ch32x035c8t6, where RST_MODE selects PA21; this board's chip is {}",
        board.chip
    );
    ensure!(
        pin != "gpio" || weird_board_config::ch32::reset_pin_gpio(board),
        "the board definition keeps PA21 as the RST input. Making it a GPIO disables the RESET pin, so declare [option_bytes] reset_pin = \"gpio\" in a local board definition (weirdo init --custom --from ch32-pico) first"
    );
    Ok(())
}

/// Read and decode the option bytes; optionally change RST_MODE.
pub fn option_bytes(
    helper: &Path,
    chip: &str,
    uid: Option<&str>,
    reset_pin: Option<&str>,
    delay: Option<&str>,
    write: bool,
) -> Result<()> {
    let mut command = Command::new(helper);
    command.args(["--chip", &chip.to_ascii_uppercase()]);
    if let Some(uid) = uid {
        command.args(["--uid", uid]);
    }
    command.arg("option-bytes");
    if let Some(pin) = reset_pin {
        command.args(["--reset-pin", pin]);
    }
    if let Some(delay) = delay {
        command.args(["--reset-delay", delay]);
    }
    if write {
        command.arg("--write");
    }
    ensure!(
        command.status()?.success(),
        "CH32 option-byte command failed; no write was retried"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weird_board_config::{
        Resolved,
        ch32::{self, FLASH_START, RAM_START},
    };
    fn config() -> Resolved {
        toml::from_str("boot='ch32-internal-flash'\nexecutor='none'\n[board]\nschema=1\nid='test'\nchip='ch32x035g8u6'\nrecovery='swd'\n[memory]\nstack_size=4096\nheap_size=0\n[flash.application]\noffset=0\nsize=28672\n").unwrap()
    }
    fn word(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn fixture(r: &Resolved) -> Vec<u8> {
        let payload = [vec![0x13, 0, 0, 0], r.identity().unwrap()].concat();
        let mut b = vec![0; 52 + 3 * 32];
        b[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        b[16..18].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&243u16.to_le_bytes());
        word(&mut b, 20, 1);
        word(&mut b, 24, FLASH_START);
        word(&mut b, 28, 52);
        b[42..44].copy_from_slice(&32u16.to_le_bytes());
        b[44..46].copy_from_slice(&3u16.to_le_bytes());
        let data_offset = b.len() as u32;
        for (i, v) in [
            1,
            data_offset,
            FLASH_START,
            FLASH_START,
            payload.len() as u32,
            payload.len() as u32,
            5,
            4,
        ]
        .into_iter()
        .enumerate()
        {
            word(&mut b, 52 + i * 4, v);
        }
        for (i, v) in [
            1,
            data_offset + payload.len() as u32,
            RAM_START,
            FLASH_START + 256,
            4,
            4,
            6,
            4,
        ]
        .into_iter()
        .enumerate()
        {
            word(&mut b, 84 + i * 4, v);
        }
        for (i, v) in [1, 0, RAM_START + 4, RAM_START + 4, 0, 256, 6, 4]
            .into_iter()
            .enumerate()
        {
            word(&mut b, 116 + i * 4, v);
        }
        b.extend(payload);
        b.extend([1, 2, 3, 4]);
        b
    }
    #[test]
    fn collects_flash_and_initialized_ram_but_not_bss() {
        let r = config();
        let b = image(&r, &fixture(&r)).unwrap();
        assert_eq!(b.len(), 260);
        assert_eq!(&b[256..], &[1, 2, 3, 4]);
        assert!(
            b[r.identity().unwrap().len() + 4..256]
                .iter()
                .all(|b| *b == 0xff)
        );
    }
    #[test]
    fn usb_profile_cannot_use_an_image_without_its_interrupt_and_recovery() {
        let mut r = config();
        r.board.console.peripheral = "usb-cdc".into();
        r.board.usb = Some(weird_board_config::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        // Correct board identity and memory ranges alone are insufficient.
        assert!(image(&r, &fixture(&r)).is_err());
    }
    #[test]
    fn option_byte_changes_follow_the_board_definition() {
        let pico = weird_board_config::Board::parse(weird_board_config::CH32_PICO).unwrap();
        option_bytes_request(&pico, None).unwrap();
        option_bytes_request(&pico, Some("reset")).unwrap();
        let error = option_bytes_request(&pico, Some("gpio"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("reset_pin = \"gpio\""), "{error}");
        let mut gpio = pico.clone();
        gpio.option_bytes = Some(weird_board_config::OptionBytes {
            reset_pin: "gpio".into(),
        });
        option_bytes_request(&gpio, Some("gpio")).unwrap();
        let qfn = config().board;
        option_bytes_request(&qfn, None).unwrap();
        for pin in ["gpio", "reset"] {
            assert!(option_bytes_request(&qfn, Some(pin)).is_err());
        }
        let fix = option_bytes_fix("gpio", Some("cdab"));
        assert!(
            fix.contains("weirdo --device cdab option-bytes --reset-pin gpio"),
            "{fix}"
        );
        assert!(fix.contains("nothing was erased"));
    }
    #[test]
    fn refuses_wrong_identity_reserved_flash_stack_and_overlaps() {
        let r = config();
        let good = fixture(&r);
        for (offset, value) in [
            (24, 0x30043100),          // D121 entry
            (96, FLASH_START + 28672), // initialized-data LMA in staged update
            (136, ch32::RAM_SIZE),     // BSS overlaps stack
            (124, RAM_START),          // BSS overlaps initialized data
            (88, u32::MAX),            // truncated file data
            (36, 4),                   // unsupported floating-point ABI
        ] {
            let mut bad = good.clone();
            word(&mut bad, offset, value);
            assert!(image(&r, &bad).is_err(), "offset {offset}");
        }
        let mut wrong = r.clone();
        wrong.board.id = "different-board".into();
        assert!(image(&wrong, &good).is_err());
        // [pioc] withholds the top 4 KiB: 13 KiB of BSS fits only without it.
        let mut pioc = r.clone();
        pioc.board.pioc = Some(weird_board_config::Pioc::default());
        for (config, fits) in [(&r, true), (&pioc, false)] {
            let mut big = fixture(config);
            word(&mut big, 136, 13 * 1024);
            assert_eq!(image(config, &big).is_ok(), fits);
        }
        assert!(image(&r, b"AIC ").is_err());
    }
}
