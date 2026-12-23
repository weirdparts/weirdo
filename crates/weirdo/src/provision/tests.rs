use super::*;

const UID: &str = "a1b2c3d400000004";
/// RDPR nRDPR USER nUSER as read on the first ch32-pico.
const SHIPPED: &str = "a55a07f8";

fn expect() -> Expect {
    Expect::from_board(&weird_board_config::Board::parse(weird_board_config::CH32_PICO).unwrap())
        .unwrap()
}
fn option_bytes(user: u8) -> String {
    format!("a55a{user:02x}{:02x}00ff00ffffffffff", !user)
}
fn selftest_line(vdd: u32, vbus: u32, led: (bool, bool), reset: &str, crash: &str) -> String {
    format!(
        "WEIRD-SELFTEST {{\"v\":1,\"board\":\"ch32-pico\",\"rev\":\"A\",\"fw\":\"welcome/1\",\"uid\":\"{}01020304\",\"vdd_mv\":{vdd},\"vbus_mv\":{vbus},\"led\":{{\"high\":{},\"low\":{}}},\"reset_flags\":\"0x10000000\",\"reset\":\"{reset}\",\"crash\":{crash},\"checks\":{{}},\"pass\":true}}",
        UID.to_ascii_uppercase(),
        led.0,
        led.1
    )
}
fn helper_stdout(chip: &str, bytes: &str, verified: bool) -> String {
    let mut s = format!(
        "{{\"event\":\"device\",\"chip\":\"{chip}\",\"uid\":\"{UID}\",\"flash_bytes\":63488}}\n{{\"event\":\"option_bytes\",\"bytes\":\"{bytes}\"}}\n"
    );
    if verified {
        s.push_str(&format!(
            "{{\"chip\":\"{chip}\",\"uid\":\"{UID}\",\"verified\":true,\"reset_acknowledged\":true}}\n"
        ));
    }
    s
}

#[derive(Default)]
struct Mock {
    calls: Vec<String>,
    helper: (bool, String, String),
    app: Option<String>,
    line: Option<String>,
    entry_fails: bool,
}
impl Station for Mock {
    fn wait(&mut self, _: Option<Duration>) -> Result<Option<Found>> {
        unreachable!()
    }
    fn enter_isp(&mut self, port: &str) -> Result<()> {
        self.calls.push(format!("enter {port}"));
        ensure!(!self.entry_fails, "USB ISP did not enumerate");
        Ok(())
    }
    fn program(&mut self, erase_all: bool) -> Result<(bool, String, String)> {
        self.calls.push(format!("program erase_all={erase_all}"));
        Ok(self.helper.clone())
    }
    fn wait_app(&mut self, uid: &str) -> Result<String> {
        self.calls.push(format!("wait_app {uid}"));
        self.app.clone().context("no port")
    }
    fn selftest(&mut self, port: &str) -> Result<String> {
        self.calls.push(format!("selftest {port}"));
        self.line.clone().context("no reply")
    }
}
fn passing() -> Mock {
    Mock {
        helper: (
            true,
            helper_stdout("CH32X035C8T6", &option_bytes(0x07), true),
            "CH32X035C8T6[0x5123] UID a1b2c3d400000004: erase 32768 bytes\n".into(),
        ),
        app: Some("/dev/cu.usbmodem1".into()),
        line: Some(selftest_line(3330, 5290, (true, false), "software", "null")),
        ..Default::default()
    }
}

#[test]
fn a_blank_board_passes_every_check() {
    let mut m = passing();
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert!(r.pass(), "{}", r.report());
    assert_eq!(
        m.calls,
        [
            "program erase_all=false",
            &format!("wait_app {UID}"),
            "selftest /dev/cu.usbmodem1"
        ]
    );
    assert_eq!(r.uid, UID);
    assert_eq!(r.chip, "CH32X035C8T6");
    assert_eq!(r.option_bytes, option_bytes(0x07));
    assert!(r.option_bytes.starts_with(SHIPPED));
    assert_eq!((r.vdd_mv, r.vbus_mv), (Some(3330), Some(5290)));
    assert_eq!(r.firmware, "welcome/1");
    assert!(r.report().contains("==== PASS ===="));
}

#[test]
fn a_running_application_is_entered_first_and_erase_is_passed_through() {
    let mut m = passing();
    let r = board(
        &mut m,
        &expect(),
        "ab",
        Found::App("/dev/cu.old".into()),
        true,
    );
    assert!(r.pass());
    assert_eq!(
        m.calls[..2],
        ["enter /dev/cu.old", "program erase_all=true"]
    );
    let mut m = Mock {
        entry_fails: true,
        ..passing()
    };
    let r = board(
        &mut m,
        &expect(),
        "ab",
        Found::App("/dev/cu.old".into()),
        false,
    );
    assert!(!r.pass());
    assert_eq!(m.calls, ["enter /dev/cu.old"]);
    assert!(r.detail.contains("ROM entry"), "{}", r.detail);
}

#[test]
fn a_factory_board_gets_pa21_as_reset_and_passes() {
    // New chips read USER 1f (PA21 GPIO); the helper writes 07 and verifies it.
    let mut stdout = helper_stdout("CH32X035C8T6", &option_bytes(0x1f), false);
    stdout.push_str(&format!(
        "{{\"event\":\"option_bytes_written\",\"bytes\":\"{}\"}}\n",
        option_bytes(0x07)
    ));
    stdout.push_str(&format!(
        "{{\"chip\":\"CH32X035C8T6\",\"uid\":\"{UID}\",\"verified\":true,\"reset_acknowledged\":true}}\n"
    ));
    let mut m = Mock {
        helper: (true, stdout, String::new()),
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert!(r.pass(), "{}", r.report());
    assert_eq!(r.option_bytes, option_bytes(0x1f));
    assert_eq!(r.option_bytes_written, option_bytes(0x07));
    assert!(r.report().contains("-> a55a07f8"), "{}", r.report());
}

#[test]
fn option_byte_and_chip_refusals_stop_before_the_self_test() {
    // The helper's RST_MODE write did not verify: nothing reported as written.
    let mut m = Mock {
        helper: (
            false,
            helper_stdout("CH32X035C8T6", &option_bytes(0x1f), false),
            "the write was acknowledged but the ROM still reports the previous option bytes\n"
                .into(),
        ),
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(m.calls, ["program erase_all=false"]);
    assert_eq!(r.results[0], Outcome::Pass);
    assert_eq!(r.results[1], Outcome::Fail);
    assert!(r.results[2..].iter().all(|o| *o == Outcome::Skip));
    assert!(r.detail.contains("a GPIO") && r.detail.contains("still reports"));
    assert!(r.option_bytes_written.is_empty());
    // A different part never reaches the option bytes.
    let mut m = Mock {
        helper: (
            false,
            helper_stdout("CH32X035G8U6", "", false),
            "expected …\n".into(),
        ),
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(r.results[0], Outcome::Fail);
    assert!(
        r.detail.contains("ROM reports CH32X035G8U6"),
        "{}",
        r.detail
    );
    // Helper failed before identifying anything: its last stderr line is kept.
    let mut m = Mock {
        helper: (false, String::new(), "no USB ISP device\n\n".into()),
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(r.detail, "chip: no USB ISP device");
}

#[test]
fn flash_usb_and_selftest_failures_are_reported() {
    let mut m = Mock {
        helper: (
            false,
            helper_stdout("CH32X035C8T6", &option_bytes(0x07), false),
            "verify failed\n".into(),
        ),
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(r.results[2], Outcome::Fail);
    assert_eq!(m.calls.len(), 1);
    let mut m = Mock {
        app: None,
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(r.results[3], Outcome::Fail);
    let mut m = Mock {
        line: None,
        ..passing()
    };
    let r = board(&mut m, &expect(), "ab", Found::Isp, false);
    assert_eq!(r.results[3], Outcome::Pass);
    assert_eq!(r.results[4], Outcome::Fail);
    assert!(!r.pass());
}

#[test]
fn thresholds_decide_each_measurement() {
    let e = expect();
    for (vdd, vbus, led, reset, crash, failing) in [
        (3135, 4400, (true, false), "power-on", "null", vec![]),
        (3465, 5600, (true, false), "pin", "null", vec![]),
        (3134, 5000, (true, false), "software", "null", vec!["vdd"]),
        (3300, 5601, (true, false), "software", "null", vec!["vbus"]),
        (3300, 120, (true, false), "software", "null", vec!["vbus"]),
        (3300, 5000, (false, false), "software", "null", vec!["led"]),
        (3300, 5000, (true, true), "software", "null", vec!["led"]),
        (3300, 5000, (true, false), "watchdog", "null", vec!["reset"]),
        (
            3300,
            5000,
            (true, false),
            "software",
            "\"PANIC at src/x.rs:1 crashes=1\"",
            vec!["reset"],
        ),
    ] {
        let mut r = Record::new("ab");
        r.uid = UID.into();
        let t = parse_selftest(&selftest_line(vdd, vbus, led, reset, crash)).unwrap();
        evaluate(&mut r, &e, &t);
        let failed: Vec<_> = CHECKS
            .iter()
            .zip(r.results)
            .filter(|(_, o)| *o == Outcome::Fail)
            .map(|(c, _)| *c)
            .collect();
        assert_eq!(failed, failing, "{vdd} {vbus} {led:?} {reset} {crash}");
    }
    // The firmware must be this board's, with the ROM's UID.
    let mut r = Record::new("ab");
    r.uid = "0011223344556677".into();
    let t = parse_selftest(&selftest_line(
        3300,
        5000,
        (true, false),
        "software",
        "null",
    ))
    .unwrap();
    evaluate(&mut r, &e, &t);
    assert_eq!(r.results[4], Outcome::Fail);
    let mut other = e.clone();
    other.board = "other".into();
    let mut r = Record::new("ab");
    r.uid = UID.into();
    evaluate(&mut r, &other, &t);
    assert!(r.detail.contains("board ch32-pico"), "{}", r.detail);
}

#[test]
fn selftest_lines_are_parsed_strictly() {
    let line = selftest_line(3330, 5290, (true, false), "software", "null");
    let t = parse_selftest(&line).unwrap();
    assert_eq!(t.uid, "A1B2C3D40000000401020304");
    assert_eq!(
        t.led,
        Led {
            high: true,
            low: false
        }
    );
    assert_eq!(t.crash, None);
    assert!(parse_selftest(&format!("  {line}\r\n")).is_ok());
    assert!(parse_selftest("WEIRD-SELFTEST {").is_err());
    assert!(parse_selftest(&line.replace("\"v\":1", "\"v\":2")).is_err());
    assert!(parse_selftest(&line.replace("\"vdd_mv\":3330,", "")).is_err());
    assert!(parse_selftest(&line.replace("WEIRD-SELFTEST ", "")).is_err());
    let escaped = selftest_line(1, 2, (true, false), "x", "\"a \\\"q\\\" \\\\ \\u0001\"");
    assert_eq!(
        parse_selftest(&escaped).unwrap().crash.as_deref(),
        Some("a \"q\" \\ \u{1}")
    );
}

#[test]
fn option_bytes_follow_the_board_definition() {
    let bytes = |s: &str| unhex(s).unwrap();
    assert_eq!(
        option_bytes_problem(&bytes(&option_bytes(0x07)), Some("reset")),
        None
    );
    assert_eq!(
        option_bytes_problem(&bytes(&option_bytes(0xe7)), Some("reset")),
        None
    );
    assert!(
        option_bytes_problem(&bytes(&option_bytes(0x1f)), Some("reset"))
            .unwrap()
            .contains("PA21 is a GPIO")
    );
    assert_eq!(
        option_bytes_problem(&bytes(&option_bytes(0x1f)), Some("gpio")),
        None
    );
    // QFN28 has no RST_MODE to compare.
    assert_eq!(
        option_bytes_problem(&bytes(&option_bytes(0x1f)), None),
        None
    );
    for (bad, why) in [("ff005aa5", "read protection"), ("a55a07ff", "complements")] {
        let s = format!("{bad}00ff00ffffffffff");
        assert!(
            option_bytes_problem(&bytes(&s), Some("reset"))
                .unwrap()
                .contains(why),
            "{s}"
        );
    }
    let wrpr = format!("{}fe", &option_bytes(0x07)[..22]);
    assert!(
        option_bytes_problem(&bytes(&wrpr), Some("reset"))
            .unwrap()
            .contains("write protection")
    );
    assert!(option_bytes_problem(&[0xa5], None).is_some());
    assert_eq!(unhex("zz"), None);
    assert_eq!(unhex("abc"), None);
}

#[test]
fn helper_output_is_parsed_line_by_line() {
    let p = parse_helper(&format!(
        "noise\n{}",
        helper_stdout("CH32X035C8T6", "a55a", true)
    ));
    assert_eq!(
        p,
        Programmed {
            chip: Some("CH32X035C8T6".into()),
            uid: Some(UID.into()),
            option_bytes: Some(vec![0xa5, 0x5a]),
            option_bytes_written: None,
            verified: true,
        }
    );
    assert_eq!(parse_helper(""), Programmed::default());
}

#[test]
fn csv_records_have_a_fixed_header_and_escaping() {
    let header = csv_header();
    assert_eq!(
        header,
        "timestamp,uid,chip,option_bytes,option_bytes_written,image_sha256,firmware,vdd_mv,vbus_mv,check_chip,check_option_bytes,check_flash,check_usb,check_identity,check_vdd,check_vbus,check_led,check_reset,overall,detail"
    );
    let mut r = Record::new("ab12");
    r.timestamp = "2026-11-11T15:00:00Z".into();
    r.uid = UID.into();
    r.chip = "CH32X035C8T6".into();
    r.fail("chip", "said \"no\", twice\nthen stopped");
    assert_eq!(
        r.csv(),
        format!(
            "2026-11-11T15:00:00Z,{UID},CH32X035C8T6,,,ab12,,,,FAIL,SKIP,SKIP,SKIP,SKIP,SKIP,SKIP,SKIP,SKIP,FAIL,\"chip: said \"\"no\"\", twice then stopped\""
        )
    );
    assert_eq!(
        r.csv().matches(',').count() - 1,
        header.matches(',').count()
    );
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.csv");
    append(&log, &r).unwrap();
    append(&log, &r).unwrap();
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 3);
    assert_eq!(text.lines().next(), Some(header.as_str()));
    fs::write(&log, "other,header\n").unwrap();
    assert!(append(&log, &r).is_err());
}

#[test]
fn timestamps_are_utc() {
    let at = |s| utc(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
    assert_eq!(at(0), "1970-01-01T00:00:00Z");
    assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(at(1_794_495_600), "2026-11-12T15:00:00Z");
}

#[test]
fn serial_numbers_extend_the_rom_uid() {
    assert!(serial_matches("A1B2C3D40000000401020304", UID));
    assert!(serial_matches(UID, UID));
    assert!(!serial_matches("CDABFB46", UID));
    assert!(!serial_matches("00ABFB46F5BCBDAF01020304", UID));
    assert!(!serial_matches("anything", ""));
}

struct Port {
    input: std::collections::VecDeque<u8>,
    requests: usize,
    reply_after: usize,
}
impl Read for Port {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = out.len().min(self.input.len()).min(7);
        if n == 0 {
            std::thread::sleep(Duration::from_millis(5));
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        for b in &mut out[..n] {
            *b = self.input.pop_front().unwrap();
        }
        Ok(n)
    }
}
impl Write for Port {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        assert_eq!(bytes, b"?");
        self.requests += 1;
        if self.requests > self.reply_after {
            self.input.extend(
                selftest_line(3300, 5000, (true, false), "software", "null")
                    .bytes()
                    .chain(*b"\r\n"),
            );
        }
        Ok(1)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_selftest_request_skips_the_banner_and_retries() {
    let banner = b"\r\nHello from your ch32-pico (rev A)!\r\n  health    all checks passed\r\n";
    let mut port = Port {
        input: banner.iter().copied().collect(),
        requests: 0,
        reply_after: 0,
    };
    let line = request_selftest(&mut port, Duration::from_secs(2)).unwrap();
    assert!(line.starts_with("WEIRD-SELFTEST {") && line.ends_with('}'));
    assert_eq!(port.requests, 1);
    // The first request is lost while the host opens the port.
    let mut port = Port {
        input: Default::default(),
        requests: 0,
        reply_after: 1,
    };
    request_selftest(&mut port, Duration::from_secs(3)).unwrap();
    assert_eq!(port.requests, 2);
    let mut silent = Port {
        input: banner.iter().copied().collect(),
        requests: 0,
        reply_after: usize::MAX,
    };
    let error = request_selftest(&mut silent, Duration::from_millis(200)).unwrap_err();
    assert!(error.to_string().contains("WEIRD-SELFTEST"));
}

#[test]
fn only_usb_console_ch32_boards_are_provisioned() {
    let e = expect();
    assert_eq!(e.chip, "CH32X035C8T6");
    assert_eq!(e.reset_pin.as_deref(), Some("reset"));
    let mut b = weird_board_config::Board::parse(weird_board_config::CH32_PICO).unwrap();
    b.option_bytes = Some(weird_board_config::OptionBytes {
        reset_pin: "gpio".into(),
    });
    assert_eq!(
        Expect::from_board(&b).unwrap().reset_pin.as_deref(),
        Some("gpio")
    );
    b.usb = None;
    assert!(
        Expect::from_board(&b)
            .unwrap_err()
            .to_string()
            .contains("USB CDC")
    );
    let d121 = weird_board_config::Board::load("guition-jc4827q343", Path::new(".")).unwrap();
    let error = Expect::from_board(&d121).unwrap_err().to_string();
    assert!(error.contains("CH32 boards"), "{error}");
}
