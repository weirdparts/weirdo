//! End-of-line provisioning for CH32 boards: wait for one board, check the
//! chip and option bytes (writing PA21's RST/GPIO function if it differs from
//! the board's), install the welcome image, run its self-test and append a
//! CSV record. Only the WCH ISP device and serial ports with the
//! board definition's USB identity are opened.
use crate::{backends::ch32, project::Project};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

pub use weirdo_core::provision::Options;

/// Board selection when no project applies.
pub const STATION_BOARD: &str = "ch32-pico";
/// The environment every `factory/<board>` project defines.
const STATION_ENV: &str = "welcome";

/// Host-side pass bands; these, not the firmware's own verdicts, decide.
pub const VDD_MV: (u32, u32) = (3135, 3465);
pub const VBUS_MV: (u32, u32) = (4400, 5600);
const SELFTEST_PREFIX: &str = "WEIRD-SELFTEST ";
const APP_WAIT: Duration = Duration::from_secs(15);
const SELFTEST_WAIT: Duration = Duration::from_secs(8);

/// The SDK's `factory/<name>` project (default: the board's id), environment
/// `welcome`, with an optional board override (catalog id or a path relative
/// to the caller).
pub fn station_project(board: Option<&str>, factory: Option<&str>) -> Result<Project> {
    let selected =
        weird_board_config::Board::load(board.unwrap_or(STATION_BOARD), &std::env::current_dir()?)?;
    ensure!(
        weird_board_config::ch32::is_chip(&selected.chip),
        "this command supports CH32 boards over USB ISP; {} uses {}",
        selected.id,
        selected.chip
    );
    let factories = crate::sdk::root()?.join("factory");
    let name = factory.unwrap_or(&selected.id);
    ensure!(
        !name.is_empty() && !name.contains(['/', '\\', '.']),
        "--factory takes a project name from the SDK's factory/ directory, not a path"
    );
    let root = factories.join(name);
    if !root.join("weird.toml").is_file() {
        let mut available: Vec<_> = fs::read_dir(&factories)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().join("weird.toml").is_file())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        available.sort();
        bail!(
            "the SDK has no factory firmware factory/{name}; available: {}. A local board definition can reuse one with --factory",
            available.join(", ")
        );
    }
    let file =
        weird_board_config::ProjectFile::parse(&fs::read_to_string(root.join("weird.toml"))?)?;
    let (name, mut config) = file.select(Some(STATION_ENV))?;
    if let Some(board) = board {
        let path = Path::new(board);
        config.board = if path.is_file() {
            path.canonicalize()?.to_string_lossy().into_owned()
        } else {
            board.into()
        };
    }
    let resolved = weird_board_config::resolve(&root, &config)?;
    Ok(Project {
        root,
        name,
        config,
        resolved,
    })
}

/// What the station expects of every board, all from the board definition.
#[derive(Clone, Debug)]
pub struct Expect {
    pub board: String,
    pub chip: String,
    /// `"reset"` or `"gpio"`; `None` where the part has no RST_MODE (QFN28).
    pub reset_pin: Option<String>,
}
impl Expect {
    pub fn from_board(board: &weird_board_config::Board) -> Result<Self> {
        ensure!(
            weird_board_config::ch32::is_chip(&board.chip),
            "provision supports CH32 boards over USB ISP; {} uses {}",
            board.id,
            board.chip
        );
        ensure!(
            board.console.peripheral == "usb-cdc" && board.usb.is_some(),
            "provision needs a board with a USB CDC console and [usb] identity for its self-test; {} has none",
            board.id
        );
        let reset_pin = (board.chip == "ch32x035c8t6").then(|| {
            board
                .option_bytes
                .as_ref()
                .map_or("reset", |o| o.reset_pin.as_str())
                .to_owned()
        });
        Ok(Self {
            board: board.id.clone(),
            chip: board.chip.to_ascii_uppercase(),
            reset_pin,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Skip,
}
impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Skip => "SKIP",
        }
    }
}

/// Logged checks, in CSV column order.
pub const CHECKS: [&str; 9] = [
    "chip",
    "option_bytes",
    "flash",
    "usb",
    "identity",
    "vdd",
    "vbus",
    "led",
    "reset",
];

#[derive(Debug)]
pub struct Record {
    pub timestamp: String,
    pub uid: String,
    pub chip: String,
    pub option_bytes: String,
    pub option_bytes_written: String,
    pub image_sha256: String,
    pub firmware: String,
    pub vdd_mv: Option<u32>,
    pub vbus_mv: Option<u32>,
    pub results: [Outcome; CHECKS.len()],
    pub detail: String,
}
impl Record {
    fn new(image_sha256: &str) -> Self {
        Self {
            timestamp: utc(SystemTime::now()),
            uid: String::new(),
            chip: String::new(),
            option_bytes: String::new(),
            option_bytes_written: String::new(),
            image_sha256: image_sha256.into(),
            firmware: String::new(),
            vdd_mv: None,
            vbus_mv: None,
            results: [Outcome::Skip; CHECKS.len()],
            detail: String::new(),
        }
    }
    fn set(&mut self, check: &str, outcome: Outcome) {
        let i = CHECKS.iter().position(|c| *c == check).unwrap();
        self.results[i] = outcome;
    }
    fn fail(&mut self, check: &str, why: impl std::fmt::Display) {
        self.set(check, Outcome::Fail);
        if !self.detail.is_empty() {
            self.detail.push_str("; ");
        }
        let _ = write!(self.detail, "{check}: {why}");
    }
    pub fn pass(&self) -> bool {
        self.results.iter().all(|r| *r == Outcome::Pass)
    }
    pub fn csv(&self) -> String {
        let mut fields = vec![
            self.timestamp.clone(),
            self.uid.clone(),
            self.chip.clone(),
            self.option_bytes.clone(),
            self.option_bytes_written.clone(),
            self.image_sha256.clone(),
            self.firmware.clone(),
            self.vdd_mv.map_or(String::new(), |v| v.to_string()),
            self.vbus_mv.map_or(String::new(), |v| v.to_string()),
        ];
        fields.extend(self.results.iter().map(|r| r.label().to_owned()));
        fields.push(if self.pass() { "PASS" } else { "FAIL" }.into());
        fields.push(self.detail.clone());
        fields
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",")
    }
    /// Operator summary: one verdict line, then one line per check.
    pub fn report(&self) -> String {
        let mut s = format!(
            "\n==== {} ====  UID {}  {}\n",
            if self.pass() { "PASS" } else { "FAIL" },
            if self.uid.is_empty() { "?" } else { &self.uid },
            self.chip
        );
        for (name, result) in CHECKS.iter().zip(self.results) {
            let value = match *name {
                "vdd" => self.vdd_mv.map(|v| format!(" {v} mV")),
                "vbus" => self.vbus_mv.map(|v| format!(" {v} mV")),
                "option_bytes" if !self.option_bytes_written.is_empty() => Some(format!(
                    " {} -> {} (RST_MODE written)",
                    self.option_bytes, self.option_bytes_written
                )),
                "option_bytes" if !self.option_bytes.is_empty() => {
                    Some(format!(" {}", self.option_bytes))
                }
                _ => None,
            };
            let _ = writeln!(
                s,
                "  {:<13}{}{}",
                name,
                result.label(),
                value.unwrap_or_default()
            );
        }
        if !self.detail.is_empty() {
            let _ = writeln!(s, "  detail: {}", self.detail);
        }
        s
    }
}

pub fn csv_header() -> String {
    let mut fields: Vec<String> = [
        "timestamp",
        "uid",
        "chip",
        "option_bytes",
        "option_bytes_written",
        "image_sha256",
        "firmware",
        "vdd_mv",
        "vbus_mv",
    ]
    .map(String::from)
    .into();
    fields.extend(CHECKS.iter().map(|c| format!("check_{c}")));
    fields.push("overall".into());
    fields.push("detail".into());
    fields.join(",")
}

fn csv_field(value: &str) -> String {
    let flat = value.replace(['\r', '\n'], " ");
    if flat.contains([',', '"']) {
        format!("\"{}\"", flat.replace('"', "\"\""))
    } else {
        flat
    }
}

/// Append one record, writing the header to a new or empty file. Refuses a
/// file whose header differs, so two formats never share a log.
pub fn append(path: &Path, record: &Record) -> Result<()> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let header = csv_header();
    let mut text = String::new();
    if existing.is_empty() {
        text.push_str(&header);
        text.push('\n');
    } else {
        ensure!(
            existing.lines().next() == Some(header.as_str()),
            "{} has a different header; use a new --log file",
            path.display()
        );
        if !existing.ends_with('\n') {
            text.push('\n');
        }
    }
    text.push_str(&record.csv());
    text.push('\n');
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.sync_data()?;
    Ok(())
}

/// ISO 8601 UTC with second resolution.
pub fn utc(time: SystemTime) -> String {
    let secs = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86400, secs % 86400);
    // Howard Hinnant's civil_from_days.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Why a device's option bytes are refused; `None` when they match.
/// `bytes` is the 12-byte READ_CONFIG layout: RDPR nRDPR USER nUSER,
/// DATA0 nDATA0 DATA1 nDATA1, WRPR0..3.
pub fn option_bytes_problem(bytes: &[u8], reset_pin: Option<&str>) -> Option<String> {
    if bytes.len() != 12 {
        return Some(format!("{} option-byte bytes, expected 12", bytes.len()));
    }
    if bytes[..2] != [0xa5, 0x5a] {
        return Some(format!(
            "read protection is set (RDPR {:02x} nRDPR {:02x})",
            bytes[0], bytes[1]
        ));
    }
    if bytes[8..] != [0xff; 4] {
        return Some(format!(
            "write protection is set (WRPR {})",
            hex(&bytes[8..])
        ));
    }
    if bytes[3] != !bytes[2] {
        return Some(format!(
            "USER {:02x} and nUSER {:02x} are not complements",
            bytes[2], bytes[3]
        ));
    }
    let actual = if (bytes[2] >> 3) & 3 == 3 {
        "gpio"
    } else {
        "reset"
    };
    match reset_pin {
        Some(expected) if expected != actual => Some(format!(
            "PA21 is {} but the board definition expects {}",
            pin_name(actual),
            pin_name(expected)
        )),
        _ => None,
    }
}
fn pin_name(pin: &str) -> &'static str {
    if pin == "gpio" {
        "a GPIO (RST disabled)"
    } else {
        "the RST input"
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(text: &str) -> Option<Vec<u8>> {
    (text.len().is_multiple_of(2) && text.is_ascii())
        .then(|| {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
                .collect()
        })
        .flatten()
}

/// What the helper's `--report flash` printed on standard output.
#[derive(Debug, Default, PartialEq)]
pub struct Programmed {
    pub chip: Option<String>,
    pub uid: Option<String>,
    pub option_bytes: Option<Vec<u8>>,
    /// Set when the helper changed RST_MODE to the board's and verified it.
    pub option_bytes_written: Option<Vec<u8>>,
    pub verified: bool,
}
pub fn parse_helper(stdout: &str) -> Programmed {
    let mut p = Programmed::default();
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let text = |key: &str| v.get(key).and_then(|s| s.as_str()).map(str::to_owned);
        match v.get("event").and_then(|e| e.as_str()) {
            Some("device") => {
                p.chip = text("chip");
                p.uid = text("uid");
            }
            Some("option_bytes") => p.option_bytes = text("bytes").and_then(|b| unhex(&b)),
            Some("option_bytes_written") => {
                p.option_bytes_written = text("bytes").and_then(|b| unhex(&b))
            }
            _ => {
                p.verified = v.get("verified") == Some(&serde_json::Value::Bool(true));
                p.uid = text("uid").or(p.uid.take());
                p.chip = text("chip").or(p.chip.take());
            }
        }
    }
    p
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Led {
    pub high: bool,
    pub low: bool,
}
/// The welcome firmware's `?` reply, format version 1.
#[derive(Debug, Deserialize, PartialEq)]
pub struct SelfTest {
    pub v: u32,
    pub board: String,
    pub fw: String,
    pub uid: String,
    pub vdd_mv: u32,
    pub vbus_mv: u32,
    pub led: Led,
    pub reset: String,
    pub reset_flags: String,
    pub crash: Option<String>,
}
pub fn parse_selftest(line: &str) -> Result<SelfTest> {
    let json = line
        .trim()
        .strip_prefix(SELFTEST_PREFIX)
        .context("not a WEIRD-SELFTEST line")?;
    let t: SelfTest = serde_json::from_str(json).context("malformed WEIRD-SELFTEST JSON")?;
    ensure!(t.v == 1, "unsupported WEIRD-SELFTEST version {}", t.v);
    Ok(t)
}

/// The USB serial number is the chip's 96-bit UID in hex; the ROM reports
/// its first 64 bits.
pub fn serial_matches(serial: &str, uid: &str) -> bool {
    !uid.is_empty() && serial.len() >= uid.len() && serial[..uid.len()].eq_ignore_ascii_case(uid)
}

/// Apply the host thresholds to a self-test reply.
pub fn evaluate(record: &mut Record, expect: &Expect, t: &SelfTest) {
    record.firmware = t.fw.clone();
    record.vdd_mv = Some(t.vdd_mv);
    record.vbus_mv = Some(t.vbus_mv);
    if t.board != expect.board {
        record.fail(
            "identity",
            format!(
                "firmware reports board {}, expected {}",
                t.board, expect.board
            ),
        );
    } else if !serial_matches(&t.uid, &record.uid) {
        record.fail(
            "identity",
            format!(
                "firmware reports UID {}, ROM reported {}",
                t.uid, record.uid
            ),
        );
    } else {
        record.set("identity", Outcome::Pass);
    }
    for (name, value, (min, max)) in [("vdd", t.vdd_mv, VDD_MV), ("vbus", t.vbus_mv, VBUS_MV)] {
        if (min..=max).contains(&value) {
            record.set(name, Outcome::Pass);
        } else {
            record.fail(name, format!("{value} mV outside {min}..={max} mV"));
        }
    }
    match (t.led.high, t.led.low) {
        (true, false) => record.set("led", Outcome::Pass),
        (high, low) => record.fail(
            "led",
            format!(
                "pad read {} when driven high and {} when driven low",
                u8::from(high),
                u8::from(low)
            ),
        ),
    }
    if let Some(crash) = &t.crash {
        record.fail("reset", format!("previous boot crashed: {crash}"));
    } else if t.reset.contains("watchdog") {
        record.fail("reset", format!("{} reset ({})", t.reset, t.reset_flags));
    } else {
        record.set("reset", Outcome::Pass);
    }
}

pub enum Found {
    Isp,
    App(String),
}

/// Everything that touches USB, so the flow can be tested without hardware.
pub trait Station {
    /// One ISP device or one matching application; `None` on timeout or quit.
    fn wait(&mut self, limit: Option<Duration>) -> Result<Option<Found>>;
    /// Ask the application on `port` to enter the ROM over 1200 baud.
    fn enter_isp(&mut self, port: &str) -> Result<()>;
    /// Run the helper's checked flash; `(success, stdout, stderr)`.
    fn program(&mut self, erase_all: bool) -> Result<(bool, String, String)>;
    /// The application's serial port with this UID, once enumerated.
    fn wait_app(&mut self, uid: &str) -> Result<String>;
    /// The `WEIRD-SELFTEST` line from `port`.
    fn selftest(&mut self, port: &str) -> Result<String>;
}

/// Provision one board that `found` located.
pub fn board<S: Station>(
    station: &mut S,
    expect: &Expect,
    image_sha256: &str,
    found: Found,
    erase_first: bool,
) -> Record {
    let mut record = Record::new(image_sha256);
    if let Found::App(port) = found {
        eprintln!("Found a running application on {port}; requesting USB ISP");
        if let Err(e) = station.enter_isp(&port) {
            record.fail("chip", format!("ROM entry through {port} failed: {e:#}"));
            return record;
        }
    }
    let (success, stdout, stderr) = match station.program(erase_first) {
        Ok(run) => run,
        Err(e) => {
            record.fail("chip", format!("ISP helper did not run: {e:#}"));
            return record;
        }
    };
    let p = parse_helper(&stdout);
    let helper_error = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("helper failed")
        .trim()
        .to_owned();
    record.uid = p.uid.clone().unwrap_or_default();
    record.chip = p.chip.clone().unwrap_or_default();
    match &p.chip {
        Some(chip) if *chip == expect.chip => record.set("chip", Outcome::Pass),
        Some(chip) => {
            record.fail(
                "chip",
                format!("ROM reports {chip}, expected {}", expect.chip),
            );
            return record;
        }
        None => {
            record.fail("chip", helper_error);
            return record;
        }
    }
    match &p.option_bytes {
        Some(bytes) => {
            record.option_bytes = hex(bytes);
            // New chips have PA21 as a GPIO; the helper sets RST_MODE to the
            // board's on the same connection and reports what it verified.
            let effective = match &p.option_bytes_written {
                Some(written) => {
                    record.option_bytes_written = hex(written);
                    written
                }
                None => bytes,
            };
            match option_bytes_problem(effective, expect.reset_pin.as_deref()) {
                None => record.set("option_bytes", Outcome::Pass),
                Some(why) => {
                    record.fail("option_bytes", format!("{why}; {helper_error}"));
                    return record;
                }
            }
        }
        None => {
            record.fail("option_bytes", helper_error);
            return record;
        }
    }
    if !(success && p.verified) {
        record.fail("flash", helper_error);
        return record;
    }
    record.set("flash", Outcome::Pass);
    let port = match station.wait_app(&record.uid) {
        Ok(port) => {
            record.set("usb", Outcome::Pass);
            port
        }
        Err(e) => {
            record.fail("usb", format!("{e:#}"));
            return record;
        }
    };
    match station
        .selftest(&port)
        .and_then(|line| parse_selftest(&line))
    {
        Ok(t) => evaluate(&mut record, expect, &t),
        Err(e) => record.fail("identity", format!("self-test: {e:#}")),
    }
    record
}

/// Send `?` until a `WEIRD-SELFTEST` line arrives; other lines (the banner)
/// are skipped.
pub fn request_selftest(port: &mut (impl Read + Write), limit: Duration) -> Result<String> {
    let deadline = Instant::now() + limit;
    let mut next_request = Instant::now();
    let mut pending = Vec::new();
    let mut buffer = [0; 256];
    while Instant::now() < deadline {
        if Instant::now() >= next_request {
            port.write_all(b"?")?;
            port.flush()?;
            next_request = Instant::now() + Duration::from_millis(1500);
        }
        match port.read(&mut buffer) {
            Ok(0) => bail!("serial port closed"),
            Ok(n) => pending.extend_from_slice(&buffer[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e.into()),
        }
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(at) = line.find(SELFTEST_PREFIX) {
                return Ok(line[at..].trim_end().to_owned());
            }
        }
        ensure!(pending.len() < 4096, "no line ending from the firmware");
    }
    bail!(
        "no WEIRD-SELFTEST reply within {}s; is the welcome firmware installed?",
        limit.as_secs()
    )
}

struct Hardware<'a> {
    helper: PathBuf,
    board: &'a weird_board_config::Board,
    image: tempfile::NamedTempFile,
    limit: u32,
    reset_pin: Option<String>,
    quit: Arc<AtomicBool>,
}
impl Hardware<'_> {
    fn ports(&self, vid: Option<u16>, pid: Option<u16>) -> Result<Vec<(String, Option<String>)>> {
        Ok(crate::serial::ports()?
            .into_iter()
            .filter_map(|p| match p.port_type {
                serialport::SerialPortType::UsbPort(u)
                    if Some(u.vid) == vid && Some(u.pid) == pid =>
                {
                    Some((p.port_name, u.serial_number))
                }
                _ => None,
            })
            .collect())
    }
    fn applications(&self) -> Result<Vec<(String, Option<String>)>> {
        if self.board.upload.reset.as_deref() != Some("usb-cdc-1200") {
            return Ok(Vec::new());
        }
        self.ports(self.board.upload.vid, self.board.upload.pid)
    }
    /// Block until no ISP device or matching application remains connected.
    fn wait_clear(&self) -> Result<bool> {
        let mut told = false;
        loop {
            let usb = self.board.usb.as_ref().unwrap();
            if ch32::count(&self.helper)? == 0
                && self.applications()?.is_empty()
                && self.ports(Some(usb.vid), Some(usb.pid))?.is_empty()
            {
                return Ok(true);
            }
            if self.quit.load(Ordering::Relaxed) {
                return Ok(false);
            }
            if !told {
                eprintln!("Unplug the board to continue.");
                told = true;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
impl Station for Hardware<'_> {
    fn wait(&mut self, limit: Option<Duration>) -> Result<Option<Found>> {
        let deadline = limit.map(|l| Instant::now() + l);
        while deadline.is_none_or(|d| Instant::now() < d) {
            // A blank board offers the ROM for only about 10 s: poll quickly.
            match ch32::count(&self.helper)? {
                0 => {}
                1 => return Ok(Some(Found::Isp)),
                n => bail!(
                    "{n} USB ISP devices are connected; a station provisions one board at a time"
                ),
            }
            let apps = self.applications()?;
            match apps.as_slice() {
                [] => {}
                [(port, _)] => return Ok(Some(Found::App(port.clone()))),
                _ => bail!(
                    "{} applications with the board's USB identity are connected; a station provisions one board at a time",
                    apps.len()
                ),
            }
            if self.quit.load(Ordering::Relaxed) {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(None)
    }
    fn enter_isp(&mut self, port: &str) -> Result<()> {
        ch32::enter(&self.helper, self.board, Some(port), true)
    }
    fn program(&mut self, erase_all: bool) -> Result<(bool, String, String)> {
        let mut command = Command::new(&self.helper);
        command.arg("--report");
        command.args(
            ch32::flash_command(
                &self.helper,
                self.board,
                None,
                self.image.path(),
                self.limit,
            )
            .get_args(),
        );
        command.arg("--require-unprotected");
        if let Some(pin) = &self.reset_pin {
            command.args(["--reset-pin", pin, "--fix-reset-pin"]);
        }
        if erase_all {
            command.arg("--erase-all");
        }
        let output = command.output().context("starting the WCH ISP helper")?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        eprint!("{stderr}");
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr,
        ))
    }
    fn wait_app(&mut self, uid: &str) -> Result<String> {
        let usb = self.board.usb.as_ref().unwrap();
        let deadline = Instant::now() + APP_WAIT;
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            seen = self.ports(Some(usb.vid), Some(usb.pid))?;
            let matching: Vec<_> = seen
                .iter()
                .filter(|(_, serial)| serial.as_deref().is_some_and(|s| serial_matches(s, uid)))
                .collect();
            match matching.as_slice() {
                [] => {}
                [(port, _)] => {
                    // Let the host CDC driver finish attaching.
                    std::thread::sleep(Duration::from_millis(500));
                    return Ok(port.clone());
                }
                _ => bail!("several serial ports report UID {uid}"),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!(
            "no {:04x}:{:04x} serial port with serial {uid}… appeared within {}s{}",
            usb.vid,
            usb.pid,
            APP_WAIT.as_secs(),
            if seen.is_empty() {
                String::new()
            } else {
                format!(
                    "; seen: {}",
                    seen.iter()
                        .map(|(p, s)| format!("{p} serial={}", s.as_deref().unwrap_or("-")))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        )
    }
    fn selftest(&mut self, port: &str) -> Result<String> {
        let mut connection = crate::serial::Connection::open(port, self.board.console.baud)?;
        // The firmware prints only to a terminal that asserts DTR.
        let _ = connection.port.write_data_terminal_ready(true);
        std::thread::sleep(Duration::from_millis(300));
        request_selftest(&mut connection.port, SELFTEST_WAIT)
    }
}

pub fn run(options: &Options, board: Option<&str>) -> Result<()> {
    // Refuse other boards before building or resolving the welcome project.
    Expect::from_board(&weird_board_config::Board::load(
        board.unwrap_or(STATION_BOARD),
        &std::env::current_dir()?,
    )?)?;
    let project = station_project(board, options.factory.as_deref())?;
    let board = &project.resolved.board;
    let expect = Expect::from_board(board)?;
    let path = match &options.image {
        Some(path) => path.clone(),
        None => crate::project::build(&project, None)?,
    };
    let bytes = crate::project::prepare(&project, &crate::project::read_image(&path)?).map_err(
        |e| {
            e.context(format!(
                "{} is not an image for the {STATION_ENV} environment on {}; build it with `weirdo build` in {}",
                path.display(),
                board.id,
                project.root.display()
            ))
        },
    )?;
    let sha: String = hex(&Sha256::digest(&bytes));
    let tools = crate::toolchain::Tools::ensure(
        &project.root,
        &project.config.toolchain,
        project.config.framework,
        false,
    )?;
    tools.ensure_target(board.target())?;
    let quit = Arc::new(AtomicBool::new(false));
    let mut station = Hardware {
        helper: tools.wch_helper()?,
        board,
        image: ch32::image_file(&bytes)?,
        limit: project.resolved.flash.as_ref().unwrap().application.size,
        reset_pin: expect.reset_pin.clone(),
        quit: quit.clone(),
    };
    eprintln!(
        "Provisioning {} ({}): image {} bytes, SHA-256 {sha}; log {}",
        board.id,
        expect.chip,
        bytes.len(),
        options.log.display()
    );
    if options.erase_first {
        eprintln!(
            "--erase-first: all code flash, including stored data, is erased before programming"
        );
    }
    if !options.repeat {
        let limit = Duration::from_secs(options.wait.unwrap_or(60));
        eprintln!(
            "Waiting up to {}s: plug in a blank board, or connect one running Weirdo firmware",
            limit.as_secs()
        );
        let found = station
            .wait(Some(limit))?
            .context("no board appeared; nothing was written. A board with other firmware needs BOOT held while plugging it in")?;
        let record = self::board(&mut station, &expect, &sha, found, options.erase_first);
        append(&options.log, &record)?;
        print!("{}", record.report());
        ensure!(record.pass(), "board failed provisioning");
        return Ok(());
    }
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            if line.is_ok_and(|l| l.trim().eq_ignore_ascii_case("q")) {
                quit.store(true, Ordering::Relaxed);
                return;
            }
        }
    });
    let (mut passed, mut failed) = (0u32, 0u32);
    loop {
        // The finished board still enumerates; never provision it twice.
        if passed + failed > 0 && !station.wait_clear()? {
            break;
        }
        eprintln!("\nPlug in the next board (q + Enter to finish).");
        let Some(found) = station.wait(options.wait.map(Duration::from_secs))? else {
            if station.quit.load(Ordering::Relaxed) {
                break;
            }
            eprintln!("No board appeared within the wait; still waiting.");
            continue;
        };
        let record = self::board(&mut station, &expect, &sha, found, options.erase_first);
        append(&options.log, &record)?;
        print!("{}", record.report());
        if record.pass() {
            passed += 1;
        } else {
            failed += 1;
        }
        println!("Totals: {passed} passed, {failed} failed");
    }
    println!(
        "\nSummary: {} boards, {passed} passed, {failed} failed. Log: {}",
        passed + failed,
        options.log.display()
    );
    ensure!(failed == 0, "{failed} board(s) failed provisioning");
    Ok(())
}

#[cfg(test)]
mod tests;
