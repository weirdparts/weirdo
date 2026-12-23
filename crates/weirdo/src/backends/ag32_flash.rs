//! AG32 main flash over SWD: erase, program and check through OpenOCD.
//!
//! Every check is a CRC-32 computed on the chip by a small SRAM routine, not a
//! read back over the wire: bulk reads of programmed flash are unreliable on
//! some probes, and SWD's parity bit does not catch every error. Option bytes
//! are never touched. Recovery from any image is to erase it here: the debug
//! port does not depend on what is in flash.
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use weird_board_config::ag32::{
    DIAGNOSTIC_ADDRESS, FABRIC_STAGE, FLASH_SECTOR, FLASH_SIZE, FLASH_START, SRAM_SIZE, SRAM_START,
};

use super::ag32::DEVICE_ID;
const DEVICE_ID_REGISTER: u32 = 0x0300_0100;
const BOOT_MODE: u32 = 0x0300_0000;
const KEYR: u32 = 0x4000_1004;
const CR: u32 = 0x4000_1010;
const AR: u32 = 0x4000_1014;
const CR_ERASE: u32 = 0x42;
const CR_PROGRAM: u32 = 0x8211;
const CR_LOCK: u32 = 0x80;
const MAILBOX: u32 = 0x2000_1000;
const PIECE: usize = 1024;

/// `ag32_crc.S`: CRC-32 of `[mailbox 0]` for `[mailbox 1]` bytes into
/// `[mailbox 2]`, then `0xc0de0000 | (length & 0xffff)` into `[mailbox 3]`.
const CRC_ROUTINE: [u32; 28] = [
    0x200012b7, 0x0002a503, 0x0042a583, 0xfff00613, 0xedb886b7, 0x32068693, 0x02058a63, 0x00054303,
    0x00664633, 0x00800393, 0x00167313, 0x00165613, 0x00030463, 0x00d64633, 0xfff38393, 0xfe0396e3,
    0x00150513, 0xfff58593, 0xfc059ae3, 0xfff64613, 0x00c2a423, 0x0042a583, 0x01059593, 0x0105d593,
    0xc0de0337, 0x0065e5b3, 0x00b2a623, 0x0000006f,
];

/// CRC-32 (IEEE), as the routine on the chip computes it.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

pub struct Flasher {
    openocd: PathBuf,
    config: PathBuf,
    directory: tempfile::TempDir,
}

impl Flasher {
    /// Find OpenOCD and check that an AG32 answers on the probe.
    pub fn connect(tools: &crate::toolchain::Tools) -> Result<Self> {
        let openocd = tools.ag32_openocd()?;
        ensure!(
            openocd.is_file(),
            "no AG32 OpenOCD at {}",
            openocd.display()
        );
        let config = match env::var_os("WEIRDO_AG32_PROBE_CFG") {
            Some(path) => PathBuf::from(path),
            // Found on OpenOCD's own script path.
            None => PathBuf::from("ag32/agrv2k.cfg"),
        };
        let directory = tempfile::tempdir().context("creating AG32 flash staging directory")?;
        let routine: Vec<u8> = CRC_ROUTINE.iter().flat_map(|w| w.to_le_bytes()).collect();
        fs::write(directory.path().join("crc.bin"), routine)?;
        let flasher = Self {
            openocd,
            config,
            directory,
        };
        let id = flasher.read(DEVICE_ID_REGISTER)?;
        ensure!(
            id == DEVICE_ID,
            "the probe reports device ID {id:#010x}, not an AG32 ({DEVICE_ID:#010x}); nothing was written"
        );
        Ok(flasher)
    }

    fn command(&self, commands: &[String]) -> Command {
        let mut command = Command::new(&self.openocd);
        command.arg("-f").arg(&self.config);
        for line in commands {
            command.args(["-c", line]);
        }
        command.args(["-c", "shutdown"]);
        command.current_dir(self.directory.path());
        command
    }

    /// One OpenOCD session; returns the words of every `mdw` line.
    fn session(&self, commands: &[String]) -> Result<Vec<(u32, Vec<u32>)>> {
        let output = self
            .command(commands)
            .output()
            .context("starting OpenOCD")?;
        let log = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() || log.contains("Error") {
            let errors: Vec<&str> = log.lines().filter(|l| l.contains("rror")).collect();
            bail!(
                "OpenOCD failed; the target state is unknown and nothing was retried:\n{}",
                errors[errors.len().saturating_sub(8)..].join("\n")
            );
        }
        Ok(log
            .lines()
            .filter_map(|line| {
                let (address, words) = line.split_once(':')?;
                let address = u32::from_str_radix(address.trim().strip_prefix("0x")?, 16).ok()?;
                let words = words
                    .split_whitespace()
                    .map(|word| u32::from_str_radix(word, 16))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((address, words))
            })
            .collect())
    }

    fn read(&self, address: u32) -> Result<u32> {
        self.session(&["halt".into(), format!("mdw {address:#x}"), "resume".into()])?
            .into_iter()
            .find(|(a, words)| *a == address && words.len() == 1)
            .map(|(_, words)| words[0])
            .with_context(|| format!("OpenOCD did not report {address:#x}"))
    }

    /// The device ID register (0x40200001 on an AG32).
    pub fn device_id(&self) -> Result<u32> {
        self.read(DEVICE_ID_REGISTER)
    }

    /// Load `firmware` at the start of SRAM (and `fabric` at its stage),
    /// run it for `run_ms`, halt, read `words` result words from the
    /// diagnostic mailbox, and resume it. Flash is never touched.
    pub fn run_in_sram(
        &self,
        firmware: &[u8],
        fabric: Option<&[u8]>,
        words: usize,
        run_ms: u32,
    ) -> Result<Vec<u32>> {
        fs::write(self.directory.path().join("firmware.bin"), firmware)?;
        let mut commands = vec!["reset halt".to_string()];
        if let Some(fabric) = fabric {
            fs::write(self.directory.path().join("fabric.bin"), fabric)?;
            commands.push(format!("load_image fabric.bin {FABRIC_STAGE:#x} bin"));
        }
        commands.extend([
            format!("load_image firmware.bin {SRAM_START:#x} bin"),
            format!("reg pc {SRAM_START:#x}"),
            format!("reg sp {:#x}", SRAM_START + SRAM_SIZE),
            "resume".into(),
            format!("sleep {run_ms}"),
            "halt".into(),
            format!("mdw {DIAGNOSTIC_ADDRESS:#x} {words}"),
            // A reset here would discard the SRAM image before anything
            // outside could observe it; resume and detach instead.
            "resume".into(),
        ]);
        let values: Vec<u32> = self
            .session(&commands)?
            .into_iter()
            .filter(|(address, _)| {
                (DIAGNOSTIC_ADDRESS..DIAGNOSTIC_ADDRESS + 4 * words as u32).contains(address)
            })
            .flat_map(|(_, words)| words)
            .collect();
        ensure!(
            values.len() == words,
            "incomplete SRAM mailbox: {} of {words} words; target state is unknown and nothing was retried",
            values.len()
        );
        Ok(values)
    }

    /// Whether the ROM will start a program in flash at power-up.
    pub fn boots_from_flash(&self) -> Result<bool> {
        Ok(self.read(BOOT_MODE)? & 1 == 0)
    }

    /// CRC-32 of a flash range, computed by the chip.
    fn chip_crc(&self, address: u32, length: u32) -> Result<u32> {
        let done = 0xc0de_0000 | (length & 0xffff);
        self.session(&[
            "halt".into(),
            format!("load_image crc.bin {SRAM_START:#x} bin"),
            format!("mww {MAILBOX:#x} {address:#x}"),
            format!("mww {:#x} {length}", MAILBOX + 4),
            format!("mww {:#x} 0", MAILBOX + 8),
            format!("mww {:#x} 0", MAILBOX + 12),
            format!("reg pc {SRAM_START:#x}"),
            "resume".into(),
        ])?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            sleep(Duration::from_millis(500));
            // Read twice: one sample can be torn by a marginal link.
            let rows = self.session(&[
                "halt".into(),
                format!("mdw {MAILBOX:#x} 4"),
                format!("mdw {MAILBOX:#x} 4"),
                "resume".into(),
            ])?;
            let rows: Vec<&Vec<u32>> = rows
                .iter()
                .filter(|(a, words)| *a == MAILBOX && words.len() == 4)
                .map(|(_, words)| words)
                .collect();
            if rows.len() == 2
                && rows[0] == rows[1]
                && rows[0][0] == address
                && rows[0][1] == length
                && rows[0][3] == done
            {
                return Ok(rows[0][2]);
            }
            ensure!(
                Instant::now() < deadline,
                "the CRC routine did not finish for {address:#x} +{length}: {rows:x?}"
            );
        }
    }

    fn check(&self, address: u32, data: &[u8], what: &str) -> Result<()> {
        let chip = self.chip_crc(address, data.len() as u32)?;
        let expected = crc32(data);
        ensure!(
            chip == expected,
            "{what} at {address:#x} +{}: chip CRC {chip:08x}, expected {expected:08x}",
            data.len()
        );
        Ok(())
    }

    fn range(address: u32, length: u32) -> Result<()> {
        ensure!(
            address >= FLASH_START
                && length != 0
                && u64::from(address) + u64::from(length)
                    <= u64::from(FLASH_START) + u64::from(FLASH_SIZE),
            "range {address:#x} +{length} is outside AG32 main flash"
        );
        Ok(())
    }

    /// Erase whole sectors covering the range and check that they are blank.
    pub fn erase(&self, address: u32, length: u32) -> Result<()> {
        Self::range(address, length)?;
        ensure!(
            address.is_multiple_of(FLASH_SECTOR),
            "erase must start on a sector"
        );
        let length = length.next_multiple_of(FLASH_SECTOR);
        let mut commands = vec!["halt".to_owned()];
        for sector in (address..address + length).step_by(FLASH_SECTOR as usize) {
            commands.extend([
                format!("mww {KEYR:#x} 0x45670123"),
                format!("mww {KEYR:#x} 0xCDEF89AB"),
                format!("mww {AR:#x} {sector:#x}"),
                format!("mww {CR:#x} {CR_ERASE:#x}"),
                format!("mww {CR:#x} {CR_LOCK:#x}"),
                "sleep 200".into(),
            ]);
        }
        commands.push("resume".into());
        self.session(&commands)?;
        self.check(address, &vec![0xff; length as usize], "erase check failed")
    }

    /// Program a blank range and check it.
    pub fn write(&self, address: u32, data: &[u8]) -> Result<()> {
        let mut data = data.to_vec();
        data.resize(data.len().next_multiple_of(4), 0xff);
        Self::range(address, data.len() as u32)?;
        self.check(address, &vec![0xff; data.len()], "the range is not blank")?;
        for (index, piece) in data.chunks(PIECE).enumerate() {
            fs::write(self.directory.path().join("piece.bin"), piece)?;
            self.session(&[
                "halt".into(),
                format!("mww {KEYR:#x} 0x45670123"),
                format!("mww {KEYR:#x} 0xCDEF89AB"),
                format!("mww {CR:#x} {CR_PROGRAM:#x}"),
                format!(
                    "load_image piece.bin {:#x} bin",
                    address + (index * PIECE) as u32
                ),
                format!("mww {CR:#x} {CR_LOCK:#x}"),
                "sleep 100".into(),
                "resume".into(),
            ])?;
        }
        self.check(address, &data, "flash does not match the image")
    }

    /// Restart the chip as a power-up would, through its reset controller.
    pub fn restart(&self) -> Result<()> {
        // The second write resets the core, so the session ends without a reply.
        let timeout = Duration::from_secs(5);
        let reset = self.command(&[
            "halt".into(),
            "mww 0x03000004 0x01000000".into(),
            "mww 0x03000004 0x00000001".into(),
        ]);
        if !finish_reset(reset, timeout)? {
            eprintln!(
                "OpenOCD timed out after flash verification. Power-cycle the board if it did not restart."
            );
        }
        // After a software reset the USB port stays off the bus until the debug
        // port is powered up again, so connect once more without touching the
        // core. A program without USB does not notice.
        sleep(Duration::from_millis(500));
        let _ = finish_reset(self.command(&[]), timeout);
        Ok(())
    }
}

// The Tigard can lose the reply and leave OpenOCD waiting in USB teardown
// even after the new firmware has enumerated. Bound only these post-write
// sessions. A timeout must never cause a second flash write or reset.
fn finish_reset(mut command: Command, timeout: Duration) -> Result<bool> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("starting OpenOCD after flash verification")?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() >= timeout {
            child.kill()?;
            child.wait()?;
            return Ok(false);
        }
        sleep(Duration::from_millis(25));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn reset_wait_is_bounded_even_when_the_probe_loses_the_reply() {
        let mut stalled = Command::new("sleep");
        stalled.arg("30");
        assert!(!finish_reset(stalled, Duration::from_millis(50)).unwrap());
        // A reset can also drop the link and return a non-zero exit code.
        assert!(finish_reset(Command::new("false"), Duration::from_secs(2)).unwrap());
    }

    #[test]
    fn host_crc_is_the_ieee_one() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(&[]), 0);
    }

    #[test]
    fn ranges_stay_inside_main_flash() {
        assert!(Flasher::range(FLASH_START, FLASH_SIZE).is_ok());
        assert!(Flasher::range(FLASH_START, FLASH_SIZE + 1).is_err());
        assert!(Flasher::range(FLASH_START - 4, 8).is_err());
        // Option bytes live at 0x81000000 and are out of reach.
        assert!(Flasher::range(0x8100_0000, 4).is_err());
    }
}
