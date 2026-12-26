//! CH32X035 configuration for the QFN28 (G8U6) and LQFP48 (C8T6) packages.
//! These parts have internal flash and SRAM only.
use crate::{Board, Environment, Resolved};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeSet, fmt::Write};

/// Exact CH32X035 parts. Each is also the Cargo feature that selects it.
pub const CHIPS: &[&str] = &["ch32x035g8u6", "ch32x035c8t6"];
pub const TARGET: &str = "riscv32imc-unknown-none-elf";
pub const FLASH_START: u32 = 0;
pub const FLASH_SIZE: u32 = 62 * 1024;
pub const RAM_START: u32 = 0x2000_0000;
pub const RAM_SIZE: u32 = 20 * 1024;
/// The PIOC's program SRAM, the top 4 KiB, withheld from the linker by `[pioc]`.
pub const PIOC_SRAM: u32 = 4 * 1024;

/// SRAM the application may link into.
pub fn ram_size(b: &Board) -> u32 {
    if b.pioc.is_some() {
        RAM_SIZE - PIOC_SRAM
    } else {
        RAM_SIZE
    }
}

/// Check `[pioc]` and return the pins it claims.
pub fn pioc_pins(b: &Board) -> Result<Vec<&str>> {
    let Some(p) = &b.pioc else {
        return Ok(Vec::new());
    };
    let mut pins = Vec::new();
    if let Some(io0) = p.io0.as_deref() {
        ensure!(
            matches!(io0, "PC7" | "PC18"),
            "pioc.io0 must be PC7 (remapped IO0) or PC18, not {io0}"
        );
        pin(&b.chip, io0).with_context(|| format!("pioc.io0 = {io0:?} is not bonded"))?;
        pins.push(io0);
    }
    if let Some(io1) = p.io1.as_deref() {
        ensure!(io1 == "PC19", "pioc.io1 must be PC19, not {io1}");
        pins.push(io1);
    }
    let swd = pins.iter().any(|p| matches!(*p, "PC18" | "PC19"));
    ensure!(
        !swd || p.release_swd,
        "the PIOC on {} takes the SWD pads (PC18 SDIO / PC19 SDCK); set pioc.release_swd = true to accept losing SWD while the PIOC owns them, or use io0 = \"PC7\" (LQFP48)",
        pins.join("/")
    );
    ensure!(
        swd || !p.release_swd,
        "pioc.release_swd is only for PC18/PC19"
    );
    if swd {
        ensure!(
            b.console.peripheral == "usb-cdc" && b.upload.reset.as_deref() == Some("usb-cdc-1200"),
            "pioc.release_swd needs USB ROM entry for recovery: console.peripheral = \"usb-cdc\" and upload.reset = \"usb-cdc-1200\" (or a BOOT button holding D+ high)"
        );
    }
    Ok(pins)
}
pub const BOOT: &str = "ch32-internal-flash";

/// Linker arguments that put tools of `weird-hal-wch` in a program. Its USB
/// driver calls functions if the linker has them. The first tool gets each
/// request, and each one passes on what is not for it.
pub fn tool_symbols(environment: &Environment) -> Vec<String> {
    let mut names = Vec::new();
    if environment.debug {
        names.extend([
            ("Exception", "debug_entry".to_owned()),
            // An `ebreak` and a trigger have an entry of their own on this processor.
            ("Breakpoint", "debug_entry".to_owned()),
            ("__usb_ready", "debug_ready".to_owned()),
            ("__debug_panic", "debug_panic".to_owned()),
        ]);
    }
    let mut last = "__usb_request";
    for (on, tool, next) in [
        (environment.debug, "debug", "__debug_request"),
        (environment.capture, "capture", "__capture_request"),
        (environment.live, "live", "__live_request"),
    ] {
        if on {
            names.push((last, format!("{tool}_request")));
            last = next;
        }
    }
    if !names.is_empty() {
        names.push(("__usb_reply", "tool_reply".to_owned()));
    }
    let symbol = |(name, to)| format!("--defsym={name}=weird_{to}");
    names.into_iter().map(symbol).collect()
}

/// Refusal for MicroPython projects; measurements are in
/// docs/internal/development/validation/ch32x035-micropython-feasibility-2026-11-11.md.
pub const MICROPYTHON_UNAVAILABLE: &str = "MicroPython is unavailable for CH32X035: the smallest upstream build with an on-device compiler, REPL and Ctrl-C is 66362 bytes for RV32IMC, more than the chip's 63488-byte flash before any USB console is added";

/// Whether `chip` is a supported CH32X035 part.
pub fn is_chip(chip: &str) -> bool {
    CHIPS.contains(&chip)
}

/// Bonded package of a CH32X035 part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    /// CH32X035G8U6.
    Qfn28,
    /// CH32X035C8T6.
    Lqfp48,
}

// Canonical GPIO names for the QFN28 package. Bonded alternate GPIO names
// are deliberately not accepted until their AFIO remapping is implemented.
const QFN28_PINS: &[&str] = &[
    "PA0", "PA1", "PA2", "PA3", "PA4", "PA5", "PA6", "PA7", "PB0", "PB1", "PB3", "PB4", "PB6",
    "PB7", "PB8", "PB9", "PB10", "PB11", "PB12", "PC0", "PC3", "PC14", "PC15", "PC16", "PC17",
    "PC18", "PC19",
];
// LQFP48 (WCH CH32X035 datasheet, LQFP48 pinout): every port A and B pin up to
// PA23/PB13 plus PC6, PC7 and PC14..PC19. PA21 is the RST input in the default
// option bytes; it is offered only to boards declaring `reset_pin = "gpio"`.
const LQFP48_PINS: &[&str] = &[
    "PA0", "PA1", "PA2", "PA3", "PA4", "PA5", "PA6", "PA7", "PA8", "PA9", "PA10", "PA11", "PA12",
    "PA13", "PA14", "PA15", "PA16", "PA17", "PA18", "PA19", "PA20", "PA22", "PA23", "PB0", "PB1",
    "PB2", "PB3", "PB4", "PB5", "PB6", "PB7", "PB8", "PB9", "PB10", "PB11", "PB12", "PB13", "PC6",
    "PC7", "PC14", "PC15", "PC16", "PC17", "PC18", "PC19",
];

impl Package {
    pub fn of(chip: &str) -> Option<Self> {
        match chip {
            "ch32x035g8u6" => Some(Self::Qfn28),
            "ch32x035c8t6" => Some(Self::Lqfp48),
            _ => None,
        }
    }
    /// Part name as marked, e.g. `CH32X035C8T6`.
    pub fn part(self) -> &'static str {
        match self {
            Self::Qfn28 => "CH32X035G8U6",
            Self::Lqfp48 => "CH32X035C8T6",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Qfn28 => "QFN28",
            Self::Lqfp48 => "LQFP48",
        }
    }
    /// Bonded GPIO names, including the USB, SWD and CC pins.
    pub fn pins(self) -> &'static [&'static str] {
        match self {
            Self::Qfn28 => QFN28_PINS,
            Self::Lqfp48 => LQFP48_PINS,
        }
    }
    fn label(self) -> String {
        format!("{} {}", self.part(), self.name())
    }
}

fn package(chip: &str) -> Result<Package> {
    Package::of(chip).with_context(|| format!("unsupported CH32 chip {chip}"))
}

/// Check that `name` is a bonded GPIO of `chip`.
pub fn pin(chip: &str, name: &str) -> Result<()> {
    let package = package(chip)?;
    if package == Package::Lqfp48 && name == "PA21" {
        bail!(
            "PA21 is the {} RST input in the default option bytes; a board whose option bytes make it a GPIO declares [option_bytes] reset_pin = \"gpio\"",
            package.part()
        );
    }
    ensure!(
        package.pins().contains(&name),
        "unsupported {} package pin {name}",
        package.label()
    );
    Ok(())
}

/// Whether the board's option bytes make PA21 a GPIO (LQFP48 only).
pub fn reset_pin_gpio(b: &Board) -> bool {
    Package::of(&b.chip) == Some(Package::Lqfp48)
        && b.option_bytes
            .as_ref()
            .is_some_and(|o| o.reset_pin == "gpio")
}

/// Check a GPIO the board assigns. PA21 is accepted when the board's option
/// bytes make it a GPIO.
pub fn board_pin(b: &Board, name: &str) -> Result<()> {
    if name == "PA21" && reset_pin_gpio(b) {
        return Ok(());
    }
    pin(&b.chip, name)
}

fn pad_id(name: &str) -> Result<u8> {
    let port = match name.as_bytes()[1] {
        b'A' => 0,
        b'B' => 1,
        _ => 2,
    };
    Ok(port * 32 + name[2..].parse::<u8>()?)
}

/// GPIO pad ID shared with the C ABI: port * 32 + pin.
pub fn pad(chip: &str, name: &str) -> Result<u8> {
    pin(chip, name)?;
    pad_id(name)
}

/// [`pad`] for a pin the board assigns, honouring its option bytes.
pub fn board_pad(b: &Board, name: &str) -> Result<u8> {
    board_pin(b, name)?;
    pad_id(name)
}

/// USART (TX, RX, AFIO remap) routes from the X035 AFIO tables (ch32-metapac,
/// WCH CH32X035 datasheet). Duplicate remaps that repeat a pin pair are omitted.
pub fn uart_routes(name: &str) -> Result<&'static [(&'static str, &'static str, u8)]> {
    Ok(match name {
        "usart1" => &[("PB10", "PB11", 0), ("PA10", "PA11", 1), ("PA7", "PB2", 3)],
        "usart2" => &[
            ("PA2", "PA3", 0),
            ("PA20", "PA19", 1),
            ("PA15", "PA16", 2),
            ("PC0", "PC1", 3),
        ],
        "usart3" => &[("PB3", "PB4", 0), ("PC18", "PC19", 1), ("PA18", "PB14", 2)],
        "usart4" => &[
            ("PB0", "PB1", 0),
            ("PA5", "PA9", 1),
            ("PC16", "PC17", 2),
            ("PB9", "PA10", 3),
            ("PB13", "PC19", 4),
            ("PC17", "PC16", 5),
        ],
        _ => bail!("CH32 console must be none, usb-cdc or usart1..usart4, not {name}"),
    })
}

/// AFIO remap of a bonded USART route on `chip`.
pub fn uart_route(chip: &str, name: &str, tx: &str, rx: &str) -> Result<u8> {
    let package = package(chip)?;
    let routes = uart_routes(name)?;
    let bonded = |p: &str| pin(chip, p).is_ok();
    if let Some(&(_, _, remap)) = routes
        .iter()
        .find(|r| (r.0, r.1) == (tx, rx) && bonded(r.0) && bonded(r.1))
    {
        return Ok(remap);
    }
    let available: Vec<_> = routes
        .iter()
        .filter(|r| bonded(r.0) && bonded(r.1))
        .map(|r| format!("tx = {:?}, rx = {:?}", r.0, r.1))
        .collect();
    bail!(
        "{} {name} console uses one of: {}",
        package.label(),
        available.join("; ")
    )
}

/// I2C1 (SCL, SDA, AFIO remap) routes.
const I2C_ROUTES: &[(&str, &str, u8)] = &[
    ("PA10", "PA11", 0),
    ("PA13", "PA14", 1),
    ("PC16", "PC17", 2),
    ("PC19", "PC18", 3),
    ("PC17", "PC16", 4),
    ("PC18", "PC19", 5),
];

/// AFIO remap of a usable I2C1 route. Routes over USB and SWD are refused.
pub fn i2c_route(chip: &str, name: &str, scl: &str, sda: &str) -> Result<u8> {
    let package = package(chip)?;
    ensure!(name == "i2c1", "CH32X035 has only bus i2c1, not {name}");
    match (scl, sda) {
        ("PC16", "PC17") | ("PC17", "PC16") => bail!(
            "i2c1 on PC16/PC17 uses the USB pins; a pull-up on PC17 at power-on also selects ROM ISP"
        ),
        ("PC19", "PC18") | ("PC18", "PC19") => {
            bail!("i2c1 on PC18/PC19 uses the SWD recovery pins required by recovery = 'swd'")
        }
        _ => {}
    }
    I2C_ROUTES
        .iter()
        .find(|r| (r.0, r.1) == (scl, sda) && pin(chip, scl).is_ok() && pin(chip, sda).is_ok())
        .map(|r| r.2)
        .with_context(|| {
            format!(
                "{} does not bond an i2c1 route on {scl}/{sda}",
                package.label()
            )
        })
}

/// SPI1 (SCK, MOSI, MISO, AFIO remap) routes from the WCH CH32X035 datasheet
/// pin table. Remap 1 (SCK PB15, NSS PB21) and remap 3 (SCK PC5, NSS PC4) are
/// listed so they are refused by bonding: only LQFP64M bonds those pins.
const SPI_ROUTES: &[(&str, &str, &str, u8)] = &[
    ("PA5", "PA7", "PA6", 0),
    ("PB15", "PA9", "PA8", 1),
    ("PA11", "PA10", "PA9", 2),
    ("PC5", "PC7", "PC6", 3),
];

/// The default SPI1 route, remap 0, bonded on every package.
pub const SPI_ROUTE: (&str, &str, &str) = ("PA5", "PA7", "PA6");

/// AFIO remap of a bonded SPI1 route on `chip`.
pub fn spi_route(chip: &str, name: &str, sck: &str, mosi: &str, miso: &str) -> Result<u8> {
    let package = package(chip)?;
    ensure!(name == "spi1", "CH32X035 has only spi1, not {name}");
    let bonded = |r: &&(&str, &str, &str, u8)| [r.0, r.1, r.2].iter().all(|p| pin(chip, p).is_ok());
    if let Some(r) = SPI_ROUTES
        .iter()
        .filter(bonded)
        .find(|r| (r.0, r.1, r.2) == (sck, mosi, miso))
    {
        return Ok(r.3);
    }
    let available: Vec<_> = SPI_ROUTES
        .iter()
        .filter(bonded)
        .map(|r| format!("sck = {:?}, mosi = {:?}, miso = {:?}", r.0, r.1, r.2))
        .collect();
    bail!(
        "{} spi1 uses one of: {}",
        package.label(),
        available.join("; ")
    )
}

/// The USB-PD CC pins.
pub const CC_PINS: [&str; 2] = ["PC14", "PC15"];

/// The X035's only system clock source, the HSI RC oscillator.
pub const HSI_HZ: u32 = 48_000_000;
/// HCLK used when `[clocks] cpu_hz` is omitted.
pub const DEFAULT_CPU_HZ: u32 = HSI_HZ;
/// RCC_CFGR0 HPRE dividers of the 48 MHz HSI (WCH `ch32x035.h`), as the
/// metapac `Hpre` variant names.
const HPRE: &[(u32, &str)] = &[
    (1, "DIV1"),
    (2, "DIV2"),
    (3, "DIV3"),
    (4, "DIV4"),
    (5, "DIV5"),
    (6, "DIV6"),
    (7, "DIV7"),
    (8, "DIV8"),
    (16, "DIV16"),
    (32, "DIV32"),
    (64, "DIV64"),
    (128, "DIV128"),
    (256, "DIV256"),
];
/// The Embassy time driver counts 1 MHz ticks from HCLK: TIM2 divides HCLK by
/// an integer prescaler and SysTick counts HCLK/8. Both are exact only for
/// multiples of 8 MHz.
pub const TIME_BASE_HZ: u32 = 8_000_000;

/// HPRE variant for a supported `cpu_hz`: 48, 24, 16 or 8 MHz.
pub fn cpu_clock(hz: u32) -> Result<&'static str> {
    let Some(&(_, hpre)) = HPRE
        .iter()
        .find(|(d, _)| HSI_HZ.is_multiple_of(*d) && HSI_HZ / d == hz)
    else {
        bail!(
            "CH32X035 clocks.cpu_hz is the 48 MHz HSI divided by 1..8, 16, 32, 64, 128 or 256; {hz} is not one of those"
        )
    };
    ensure!(
        hz.is_multiple_of(TIME_BASE_HZ),
        "CH32X035 clocks.cpu_hz = {hz}: the time driver needs exact 1 MHz ticks (TIM2 prescaler, SysTick at HCLK/8), so use 48, 24, 16 or 8 MHz"
    );
    Ok(hpre)
}

/// Board CPU clock, refusing combinations the clock cannot serve.
fn check_clock(b: &Board) -> Result<u32> {
    let hz = b.clocks.cpu_hz.unwrap_or(DEFAULT_CPU_HZ);
    cpu_clock(hz)?;
    ensure!(
        b.usb.is_none() || hz == HSI_HZ,
        "USB FS on CH32X035 needs HCLK = 48 MHz; the USB console is unavailable at clocks.cpu_hz = {hz}"
    );
    ensure!(
        b.usb_pd.is_none() || matches!(hz, 48_000_000 | 24_000_000),
        "USB-PD BMC timing needs clocks.cpu_hz = 48 or 24 MHz, not {hz}"
    );
    if !matches!(b.console.peripheral.as_str(), "none" | "usb-cdc") {
        // USART BRR = HCLK / baud, at least 16, within 2 % of the request.
        let baud = b.console.baud;
        let brr = (hz + baud / 2) / baud;
        ensure!(
            (16..=0xffff).contains(&brr) && (hz / brr).abs_diff(baud) * 50 <= baud,
            "console baud {baud} is not reachable within 2 % from a {hz} Hz clock"
        );
    }
    Ok(hz)
}

/// HID report names accepted in `[usb] hid`, in report-bit order.
pub const HID_REPORTS: [&str; 4] = ["keyboard", "mouse", "consumer", "gamepad"];

/// `[usb] hid` as the weird-hal `HidReports` bit set.
pub fn hid_reports(names: &[String]) -> Result<u8> {
    let mut bits = 0u8;
    for name in names {
        let bit = HID_REPORTS
            .iter()
            .position(|r| r == name)
            .with_context(|| {
                format!("usb.hid entries are keyboard, mouse, consumer or gamepad, not {name:?}")
            })?;
        ensure!(bits & (1 << bit) == 0, "usb.hid lists {name:?} twice");
        bits |= 1 << bit;
    }
    Ok(bits)
}

pub fn validate_board(b: &Board) -> Result<()> {
    ensure!(
        b.schema == 1 && crate::identifier(&b.id),
        "invalid board schema or id"
    );
    package(&b.chip)?;
    ensure!(
        b.upload.vid.is_some() == b.upload.pid.is_some(),
        "USB hints need both vid and pid"
    );
    ensure!(
        b.upload
            .reset
            .as_deref()
            .is_none_or(|r| matches!(r, "usb-cdc-1200" | "manual-isp")),
        "CH32 reset must be usb-cdc-1200 or manual-isp"
    );
    ensure!(
        b.recovery.as_deref() == Some("swd"),
        "CH32 persistent support requires recovery = 'swd'; preserve PC18/PC19 and an independent WCH-Link recovery route"
    );
    // The ROM only samples a BOOT button (a D+ pull-up) after power-on. A
    // declared button lets board::init() enter ROM ISP on any reset with it held.
    if let Some(button) = &b.boot_button {
        ensure!(
            button.pin == "PC17" && button.active_high,
            "a CH32 boot_button must be the D+ pull-up: pin = \"PC17\", active_high = true"
        );
        ensure!(
            b.usb.is_some(),
            "a CH32 boot_button needs the USB console; it shares D+ (PC17)"
        );
    }
    check_clock(b)?;
    ensure!(
        b.psram == crate::Psram::default()
            && b.nor.is_none()
            && b.display.is_none()
            && b.touch.is_none(),
        "CH32 external memory, display and touch are not implemented"
    );
    let mut used = BTreeSet::from(["PC18".to_owned(), "PC19".to_owned()]);
    match b.console.peripheral.as_str() {
        "none" | "usb-cdc" => ensure!(
            b.console.tx.is_empty() && b.console.rx.is_empty(),
            "CH32 {} console does not take UART pins",
            b.console.peripheral
        ),
        name => {
            uart_route(&b.chip, name, &b.console.tx, &b.console.rx)?;
            ensure!(
                ![&b.console.tx, &b.console.rx]
                    .iter()
                    .any(|p| matches!(p.as_str(), "PC16" | "PC17")),
                "{name} console on PC16/PC17 uses the USB pins; an idle-high line on PC17 at power-on also selects ROM ISP"
            );
        }
    }
    ensure!(
        (1200..=3_000_000).contains(&b.console.baud),
        "invalid console baud"
    );
    if b.upload.reset.as_deref() == Some("usb-cdc-1200") {
        ensure!(
            b.upload.vid.is_some() && b.usb.is_some(),
            "1200-baud entry requires application USB VID/PID; the running firmware must implement the trigger"
        );
    }
    ensure!(
        b.usb.is_some() == (b.console.peripheral == "usb-cdc"),
        "USB CDC requires a [usb] identity and supply_mv"
    );
    if let Some(usb) = &b.usb {
        ensure!(
            usb.vid != 0 && usb.pid != 0 && matches!(usb.supply_mv, 3300 | 5000),
            "USB requires nonzero vid/pid and supply_mv = 3300 or 5000"
        );
        ensure!(
            usb.product.is_some() || (b.id.is_ascii() && b.id.len() <= 31),
            "USB product id must be at most 31 ASCII characters"
        );
        for text in [&usb.manufacturer, &usb.product].into_iter().flatten() {
            ensure!(
                (1..=31).contains(&text.len()) && text.bytes().all(|c| (b' '..=b'~').contains(&c)),
                "usb.manufacturer and usb.product must be 1..31 printable ASCII characters"
            );
        }
        hid_reports(&usb.hid)?;
    }
    if let Some(pd) = &b.usb_pd {
        ensure!(
            (5000..=20000).contains(&pd.max_mv) && pd.max_mv.is_multiple_of(50),
            "usb_pd.max_mv must be 5000..=20000 in 50 mV steps"
        );
        used.extend(CC_PINS.map(str::to_owned));
    }
    if let Some(o) = &b.option_bytes {
        ensure!(
            package(&b.chip)? == Package::Lqfp48,
            "[option_bytes] is only defined for ch32x035c8t6, where RST_MODE selects PA21"
        );
        ensure!(
            matches!(o.reset_pin.as_str(), "reset" | "gpio"),
            "option_bytes.reset_pin must be \"reset\" or \"gpio\""
        );
    }
    let pioc = pioc_pins(b)?;
    if b.pioc.as_ref().is_some_and(|p| p.release_swd) {
        used.remove("PC18");
        used.remove("PC19");
    }
    let mut claim = |pin: &str, what: &str| -> Result<()> {
        ensure!(
            used.insert(pin.to_owned()),
            "{what} pin {pin} is already assigned or reserved for USB, USB-PD or SWD"
        );
        Ok(())
    };
    if b.console.peripheral == "usb-cdc" {
        claim("PC16", "USB")?;
        claim("PC17", "USB")?;
    } else if b.console.peripheral != "none" {
        claim(&b.console.tx, "console")?;
        claim(&b.console.rx, "console")?;
    }
    for p in pioc {
        claim(p, "PIOC")?;
    }
    for (name, bus) in &b.buses {
        i2c_route(&b.chip, name, &bus.scl, &bus.sda)?;
        ensure!(
            matches!(bus.frequency_hz, 100_000 | 400_000),
            "{name} frequency_hz must be 100000 or 400000"
        );
        claim(&bus.scl, name)?;
        claim(&bus.sda, name)?;
    }
    for (name, spi) in &b.spi {
        spi_route(&b.chip, name, &spi.sck, &spi.mosi, &spi.miso)?;
        for p in [&spi.sck, &spi.mosi, &spi.miso] {
            claim(p, name)?;
        }
    }
    for (name, p) in &b.pins {
        ensure!(
            crate::identifier(name)
                && !name.contains('-')
                && name.as_bytes()[0].is_ascii_lowercase(),
            "pin roles must be lowercase Rust identifiers: {name}"
        );
        board_pin(b, &p.pin)?;
        claim(&p.pin, "named")?;
    }
    Ok(())
}

pub fn validate_resolved(r: &Resolved) -> Result<()> {
    ensure!(
        r.boot == BOOT,
        "CH32X035 requires boot = '{BOOT}'; USB ISP cannot run an SRAM image"
    );
    ensure!(
        matches!(r.runtime.as_str(), "none" | "embassy"),
        "unsupported CH32 executor"
    );
    ensure!(
        r.linker_script.is_none(),
        "custom CH32 linker scripts are not supported; configure flash.application and memory instead"
    );
    ensure!(
        r.memory.stack_size >= 1024
            && r.memory.stack_size < ram_size(&r.board)
            && r.memory.stack_size.is_multiple_of(16),
        "CH32 stack must be 16-byte aligned and fit {} KiB SRAM",
        ram_size(&r.board) / 1024
    );
    ensure!(
        r.memory.heap_size == 0,
        "CH32 heap allocation is not implemented"
    );
    let flash = r.flash.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "CH32 requires flash.application to bound programming and preserve reserved flash"
        )
    })?;
    ensure!(
        flash.application.offset == 0
            && (8192..=FLASH_SIZE).contains(&flash.application.size)
            && flash.application.size.is_multiple_of(1024),
        "CH32 application must start at flash offset 0, be 1 KiB aligned, and occupy 8..62 KiB"
    );
    if let Some(data) = &flash.filesystem {
        let app_end = flash.application.offset + flash.application.size;
        ensure!(
            data.size > 0
                && data.offset >= app_end
                && data.offset.is_multiple_of(256)
                && data.size.is_multiple_of(256)
                && data
                    .offset
                    .checked_add(data.size)
                    .is_some_and(|end| end <= FLASH_SIZE),
            "CH32 flash.filesystem is a raw data partition: 256-byte pages above the application, inside 62 KiB"
        );
    }
    Ok(())
}

/// QingKe's upstream link.x includes memory.x. Do not duplicate its startup ABI.
pub fn memory_x(r: &Resolved) -> Result<String> {
    r.validate()?;
    Ok(format!(
        "MEMORY {{\n  FLASH : ORIGIN = 0x00000000, LENGTH = {}\n  RAM : ORIGIN = 0x20000000, LENGTH = {}\n}}\n",
        r.flash.as_ref().unwrap().application.size,
        ram_size(&r.board)
    ) + if r.board.pioc.is_some() {
        "/* [pioc]: 0x20004000..0x20005000 is the PIOC program SRAM. */\n"
    } else {
        ""
    } + "REGION_ALIAS(\"REGION_TEXT\", FLASH);\nREGION_ALIAS(\"REGION_RODATA\", FLASH);\nREGION_ALIAS(\"REGION_DATA\", RAM);\nREGION_ALIAS(\"REGION_BSS\", RAM);\nREGION_ALIAS(\"REGION_HEAP\", RAM);\nREGION_ALIAS(\"REGION_STACK\", RAM);\n")
}
pub fn identity_linker(r: &Resolved) -> String {
    format!(
        "SECTIONS {{ .weirdo.board : {{ KEEP(*(.weirdo.board)) }} > FLASH }} INSERT AFTER .rodata;\nASSERT(_stack_end <= ORIGIN(RAM) + LENGTH(RAM) - {}, \"CH32 static RAM overlaps reserved stack\")\nPROVIDE(__weird_stack_limit = ORIGIN(RAM) + LENGTH(RAM) - {});\n",
        r.memory.stack_size, r.memory.stack_size
    )
}
pub fn board_source(r: &Resolved, identity: bool) -> Result<String> {
    let cpu_hz = check_clock(&r.board)?;
    let mut s = format!(
        "pub const MODEL: &str = {:?};\npub const CHIP: &str = {:?};\n/// HCLK: the 48 MHz HSI through the AHB prescaler.\npub const CPU_HZ: u32 = {cpu_hz};\n",
        r.board.id, r.board.chip
    );
    if identity {
        let bytes = r.identity()?;
        writeln!(
            s,
            "#[used]\n#[unsafe(link_section = \".weirdo.board\")]\nstatic BOARD_IDENTITY: [u8; {}] = {:?};",
            bytes.len(),
            bytes
        )?;
    }
    if !r.board.pins.is_empty() {
        s.push_str("#[allow(unused_macros)]\nmacro_rules! pin {\n");
        for (role, p) in &r.board.pins {
            writeln!(s, "($p:ident, {role}) => {{ $p.{} }};", p.pin)?;
        }
        s.push_str("}\n#[allow(unused_imports)]\npub(crate) use pin;\n");
        for (role, p) in &r.board.pins {
            writeln!(
                s,
                "pub const {}_ACTIVE_HIGH: bool = {};",
                role.to_uppercase(),
                p.active_high
            )?;
        }
    }
    s.push_str("pub fn init() -> weird_hal::chip::Peripherals {\n");
    if r.board.boot_button.is_some() {
        // Before clocks and USB: BOOT held through any reset enters ROM ISP.
        s.push_str(" weird_hal::usb::enter_rom_if_boot_held();\n");
    }
    if r.board.usb.is_some() {
        // Count watchdog resets toward crash-loop ROM entry before user code runs.
        s.push_str(" weird_hal::crash::boot();\n");
    }
    writeln!(
        s,
        " weird_hal::chip::init(weird_hal::chip::Config {{\n  rcc: weird_hal::chip::rcc::Config {{ ahb_pre: weird_hal::chip::pac::rcc::vals::Hpre::{} }},\n  ..Default::default()\n }})\n}}",
        cpu_clock(cpu_hz)?
    )?;
    if let Some(data) = r.flash.as_ref().and_then(|f| f.filesystem.as_ref()) {
        writeln!(
            s,
            "pub const STORAGE_PARTITION: (u32, u32) = ({:#x}, {:#x});\n/// Raw internal-flash data partition from weird.toml `flash.filesystem`; no filesystem is mounted.\npub fn storage(flash: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::FLASH>) -> weird_hal::flash::Storage {{ weird_hal::flash::Storage::new(flash, STORAGE_PARTITION.0, STORAGE_PARTITION.1).unwrap() }}",
            data.offset, data.size
        )?;
    }
    if !matches!(r.board.console.peripheral.as_str(), "none" | "usb-cdc") {
        let c = &r.board.console;
        let remap = uart_route(&r.board.chip, &c.peripheral, &c.tx, &c.rx)?;
        let n = &c.peripheral[5..];
        writeln!(
            s,
            "pub const CONSOLE_BAUD: u32 = {baud};\n/// Blocking console UART on {tx}/{rx}; `core::fmt::Write`, `blocking_read` and `blocking_write`.\npub fn uart_console(uart: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::USART{n}>, rx: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{rx}>, tx: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{tx}>) -> weird_hal::chip::usart::Uart<'static, weird_hal::chip::peripherals::USART{n}, weird_hal::chip::mode::Blocking> {{ let mut config = weird_hal::chip::usart::Config::default(); config.baudrate = CONSOLE_BAUD; weird_hal::chip::usart::Uart::new_blocking::<{remap}>(uart, rx, tx, config).unwrap() }}",
            baud = c.baud,
            tx = c.tx,
            rx = c.rx,
        )?;
    }
    for (name, bus) in &r.board.buses {
        writeln!(
            s,
            "pub const {upper}_HZ: u32 = {hz};\n/// Blocking I2C master on {scl}/{sda}, from `[buses.{name}]`. External pull-ups are required.\npub fn {name}(i2c: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::I2C1>, scl: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{scl}>, sda: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{sda}>) -> weird_hal::i2c::I2c {{ weird_hal::i2c::I2c::new(i2c, scl.into(), sda.into(), {upper}_HZ).unwrap_or_else(|_| unreachable!()) }}",
            upper = name.to_uppercase(),
            hz = bus.frequency_hz,
            scl = bus.scl,
            sda = bus.sda,
        )?;
    }
    for (name, spi) in &r.board.spi {
        writeln!(
            s,
            "/// SPI1 master on {sck} SCK, {mosi} MOSI, {miso} MISO, from `[spi.{name}]`; 1 MHz, mode 0 until configured.\npub fn {name}(spi: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::SPI1>, sck: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{sck}>, mosi: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{mosi}>, miso: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::{miso}>) -> weird_hal::spi::Spi {{ weird_hal::spi::Spi::new(spi, sck.into(), mosi.into(), miso.into()).unwrap_or_else(|_| unreachable!()) }}",
            sck = spi.sck,
            mosi = spi.mosi,
            miso = spi.miso,
        )?;
    }
    if let Some(pd) = &r.board.usb_pd {
        writeln!(
            s,
            "/// Highest VBUS voltage this board's wiring tolerates; USB-PD requests never exceed it.\npub const USB_PD_MAX_MV: u32 = {};",
            pd.max_mv
        )?;
    }
    if let Some(p) = &r.board.pioc {
        let pad = |name: &Option<String>| -> Result<String> {
            Ok(match name {
                Some(n) => format!("Some({})", self::pad(&r.board.chip, n)?),
                None => "None".into(),
            })
        };
        let arg = |name: &Option<String>| match name {
            Some(n) => format!("Some($p.{n}.into())"),
            None => "None".into(),
        };
        writeln!(
            s,
            "/// PIOC IO0/IO1 pads (port * 32 + pin) from `[pioc]`.\npub const PIOC_IO0: Option<u8> = {};\npub const PIOC_IO1: Option<u8> = {};\n/// `board::pioc!(p)`: the PIOC with the `[pioc]` pins; needs weird-hal's `pioc` feature.\n#[allow(unused_macros)]\nmacro_rules! pioc {{ ($p:ident) => {{ weird_hal::pioc::Pioc::new({}, {}) }}; }}\n#[allow(unused_imports)]\npub(crate) use pioc;\n/// `board::pioc_pins!(p)`: the `[pioc]` pins as `(io0, io1)` options.\n#[allow(unused_macros)]\nmacro_rules! pioc_pins {{ ($p:ident) => {{ ({}, {}) }}; }}\n#[allow(unused_imports)]\npub(crate) use pioc_pins;",
            pad(&p.io0)?,
            pad(&p.io1)?,
            arg(&p.io0),
            arg(&p.io1),
            arg(&p.io0),
            arg(&p.io1),
        )?;
    }
    if let Some(usb) = &r.board.usb {
        let hid = hid_reports(&usb.hid)?;
        if hid != 0 {
            s.push_str("const _: () = assert!(weird_hal::usb::HID, \"board [usb] hid needs the weird-hal `usb-hid` feature\");\n");
        }
        if usb.midi {
            s.push_str("const _: () = assert!(weird_hal::usb::MIDI, \"board [usb] midi needs the weird-hal `usb-midi` feature\");\n");
        }
        writeln!(
            s,
            "/// Starts the USB console{extra}; take class handles with `weird_hal::usb::Hid::take()` / `Midi::take()`.\npub fn usb_console(usb: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::USBFS>, dm: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::PC16>, dp: weird_hal::chip::Peri<'static, weird_hal::chip::peripherals::PC17>) -> weird_hal::usb::Console {{ weird_hal::usb::Console::start(usb, dm, dp, weird_hal::usb::Config {{ vid: {vid}, pid: {pid}, product: {product}, manufacturer: {manufacturer:?}, supply: weird_hal::usb::Supply::{supply}, classes: weird_hal::usb::Classes {{ hid: weird_hal::usb::HidReports::from_bits({hid}), midi: {midi} }} }}) }}",
            extra = if hid != 0 || usb.midi {
                " and its configured HID/MIDI functions"
            } else {
                ""
            },
            vid = usb.vid,
            pid = usb.pid,
            product = usb
                .product
                .as_ref()
                .map_or("MODEL".to_owned(), |p| format!("{p:?}")),
            manufacturer = usb.manufacturer.as_deref().unwrap_or("weird.parts"),
            supply = if usb.supply_mv == 3300 { "V3_3" } else { "V5" },
            midi = usb.midi,
        )?;
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn resolved() -> Resolved {
        Resolved {
            board: Board::parse(
                "schema=1\nid='custom-x035'\nchip='ch32x035g8u6'\nrecovery='swd'\n",
            )
            .unwrap(),
            boot: BOOT.into(),
            runtime: "embassy".into(),
            memory: Default::default(),
            flash: Some(crate::FlashLayout {
                application: crate::MemoryRegion {
                    offset: 0,
                    size: 28 * 1024,
                },
                filesystem: None,
            }),
            linker_script: None,
            fabric: None,
        }
    }
    #[test]
    fn chip_limits_and_recovery_are_not_inherited_from_d121() {
        let r = resolved();
        r.validate().unwrap();
        assert_eq!(r.board.target(), TARGET);
        assert_eq!(r.board.psram_bytes(), 0);
        let mut b = r.board.clone();
        b.pins.insert(
            "led".into(),
            crate::NamedPin {
                pin: "PB12".into(),
                active_high: false,
            },
        );
        b.validate().unwrap();
        for pin in ["PC18", "PC19", "PB5", "PD0", "PA8"] {
            b.pins.get_mut("led").unwrap().pin = pin.into();
            assert!(b.validate().is_err(), "{pin}");
        }
        b.pins.clear();
        b.recovery = None;
        assert!(b.validate().is_err());
        let mut wrong = r.clone();
        wrong.boot = "d121-rom-sram".into();
        assert!(wrong.validate().is_err());
        for size in [0, 4096, 28 * 1024 + 1, FLASH_SIZE + 1024] {
            let mut wrong = r.clone();
            wrong.flash.as_mut().unwrap().application.size = size;
            assert!(wrong.validate().is_err());
        }
        let mut wrong = r.clone();
        wrong.memory.heap_size = 16;
        assert!(wrong.validate().is_err());
        let mut wrong = r.clone();
        wrong.flash.as_mut().unwrap().application.offset = 1024;
        assert!(wrong.validate().is_err());
    }
    #[test]
    fn serial_trigger_is_an_upload_hint_not_firmware_identity_or_recovery() {
        let mut r = resolved();
        r.board.console.peripheral = "usb-cdc".into();
        r.board.usb = Some(crate::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        let mut other = r.clone();
        other.board.upload = crate::UploadHints {
            vid: Some(0x1209),
            pid: Some(0xd035),
            reset: Some("usb-cdc-1200".into()),
        };
        assert_eq!(r.fingerprint().unwrap(), other.fingerprint().unwrap());
        other.board.recovery = None;
        assert!(other.validate().is_err());
    }
    #[test]
    fn usb_electrical_config_and_identity_are_checked() {
        let mut r = resolved();
        r.board.console.peripheral = "usb-cdc".into();
        assert!(r.validate().is_err());
        r.board.usb = Some(crate::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        r.validate().unwrap();
        let identity = r.identity().unwrap();
        r.board.usb.as_mut().unwrap().supply_mv = 5000;
        assert!(r.verify_identity(&identity).is_err());
        r.board.usb.as_mut().unwrap().supply_mv = 1800;
        assert!(r.validate().is_err());
        r.board.usb.as_mut().unwrap().supply_mv = 3300;
        r.board.pins.insert(
            "bad".into(),
            crate::NamedPin {
                pin: "PC17".into(),
                active_high: true,
            },
        );
        assert!(r.validate().is_err());
    }
    #[test]
    fn uart_console_and_i2c_routes_follow_qfn28_bonding() {
        let mut r = resolved();
        r.board.console.peripheral = "usart2".into();
        r.board.console.tx = "PA2".into();
        r.board.console.rx = "PA3".into();
        r.board.upload.reset = Some("manual-isp".into());
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("USART2") && source.contains("new_blocking::<0>"));
        r.board.pins.insert(
            "led".into(),
            crate::NamedPin {
                pin: "PA2".into(),
                active_high: true,
            },
        );
        assert!(r.validate().is_err(), "console pin reused");
        r.board.pins.clear();
        r.board.console.rx = "PB11".into();
        assert!(r.validate().is_err(), "mismatched route");
        r.board.console.rx = "PA3".into();
        r.board.upload.reset = Some("usb-cdc-1200".into());
        assert!(r.validate().is_err(), "1200-baud entry needs USB");
        r.board.upload.reset = None;
        for (scl, sda, why) in [
            ("PC17", "PC16", "power-on"),
            ("PC19", "PC18", "SWD"),
            ("PA10", "PA11", "bond"),
        ] {
            r.board.buses.insert(
                "i2c1".into(),
                crate::I2c {
                    scl: scl.into(),
                    sda: sda.into(),
                    frequency_hz: 100_000,
                },
            );
            let error = r.validate().unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }
    #[test]
    fn lqfp48_offers_its_extra_pins_and_routes() {
        let mut r = resolved();
        r.board.chip = "ch32x035c8t6".into();
        r.validate().unwrap();
        let mut b = r.board.clone();
        for pin in ["PA8", "PA23", "PB2", "PB13", "PC7"] {
            b.pins.insert(
                "io".into(),
                crate::NamedPin {
                    pin: pin.into(),
                    active_high: true,
                },
            );
            b.validate().unwrap();
        }
        for pin in ["PA21", "PA24", "PB14", "PC0", "PC3", "PC18"] {
            b.pins.get_mut("io").unwrap().pin = pin.into();
            assert!(b.validate().is_err(), "{pin}");
        }
        assert!(
            pin("ch32x035c8t6", "PA21")
                .unwrap_err()
                .to_string()
                .contains("RST")
        );
        assert_eq!(pad("ch32x035c8t6", "PB13").unwrap(), 45);
        assert_eq!(pad("ch32x035c8t6", "PC19").unwrap(), 83);
        assert_eq!(
            uart_route("ch32x035c8t6", "usart2", "PA15", "PA16").unwrap(),
            2
        );
        assert_eq!(
            uart_route("ch32x035c8t6", "usart4", "PA5", "PA9").unwrap(),
            1
        );
        assert!(uart_route("ch32x035g8u6", "usart4", "PA5", "PA9").is_err());
        assert!(uart_route("ch32x035c8t6", "usart3", "PA18", "PB14").is_err());
        assert_eq!(
            i2c_route("ch32x035c8t6", "i2c1", "PA10", "PA11").unwrap(),
            0
        );
        assert_eq!(
            i2c_route("ch32x035c8t6", "i2c1", "PA13", "PA14").unwrap(),
            1
        );
        assert!(i2c_route("ch32x035c8t6", "i2c1", "PA11", "PA10").is_err());
        r.board.console.peripheral = "usart2".into();
        r.board.console.tx = "PA15".into();
        r.board.console.rx = "PA16".into();
        r.board.upload.reset = Some("manual-isp".into());
        r.board.buses.insert(
            "i2c1".into(),
            crate::I2c {
                scl: "PA10".into(),
                sda: "PA11".into(),
                frequency_hz: 400_000,
            },
        );
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("new_blocking::<2>"), "{source}");
        assert!(source.contains("pub fn i2c1(") && source.contains("I2C1_HZ: u32 = 400000"));
        r.board.pins.insert(
            "clash".into(),
            crate::NamedPin {
                pin: "PA11".into(),
                active_high: true,
            },
        );
        assert!(r.validate().is_err(), "bus pin reused");
        r.board.pins.clear();
        r.board.console.tx = "PC18".into();
        r.board.console.rx = "PC19".into();
        r.board.console.peripheral = "usart3".into();
        assert!(r.validate().is_err(), "console over SWD");
        r.board.console.peripheral = "usart4".into();
        r.board.console.tx = "PC16".into();
        r.board.console.rx = "PC17".into();
        let error = r.validate().unwrap_err().to_string();
        assert!(error.contains("USB pins"), "{error}");
    }
    #[test]
    fn usb_classes_and_strings_are_checked_and_generated() {
        let mut r = resolved();
        r.board.console.peripheral = "usb-cdc".into();
        r.board.usb = Some(crate::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        let plain = board_source(&r, false).unwrap();
        assert!(plain.contains("product: MODEL, manufacturer: \"weird.parts\""));
        assert!(plain.contains("HidReports::from_bits(0), midi: false"));
        assert!(!plain.contains("usb::HID"));
        let fingerprint = r.fingerprint().unwrap();
        let usb = r.board.usb.as_mut().unwrap();
        usb.hid = vec!["gamepad".into(), "keyboard".into()];
        usb.midi = true;
        usb.product = Some("Pad \"one\"".into());
        r.validate().unwrap();
        assert_ne!(r.fingerprint().unwrap(), fingerprint);
        let source = board_source(&r, false).unwrap();
        assert!(source.contains("HidReports::from_bits(9), midi: true"));
        assert!(source.contains("product: \"Pad \\\"one\\\"\""));
        assert!(source.contains("assert!(weird_hal::usb::HID"));
        assert!(source.contains("assert!(weird_hal::usb::MIDI"));
        for bad in [
            vec!["joystick".to_owned()],
            vec!["mouse".to_owned(), "mouse".to_owned()],
        ] {
            r.board.usb.as_mut().unwrap().hid = bad;
            assert!(r.validate().is_err());
        }
        r.board.usb.as_mut().unwrap().hid.clear();
        for bad in ["", "\u{e9}", "a\tb", &"x".repeat(32)] {
            r.board.usb.as_mut().unwrap().manufacturer = Some(bad.into());
            assert!(r.validate().is_err(), "{bad:?}");
        }
        // A product string lifts the limit on the board id it replaces.
        r.board.usb.as_mut().unwrap().manufacturer = None;
        r.board.id = "a-board-id-that-is-longer-than-31-chars".into();
        r.validate().unwrap();
        r.board.usb.as_mut().unwrap().product = None;
        assert!(r.validate().is_err());
    }
    #[test]
    fn spi_routes_follow_package_bonding() {
        assert_eq!(
            spi_route("ch32x035g8u6", "spi1", "PA5", "PA7", "PA6").unwrap(),
            0
        );
        assert_eq!(
            spi_route("ch32x035c8t6", "spi1", "PA11", "PA10", "PA9").unwrap(),
            2
        );
        let qfn = spi_route("ch32x035g8u6", "spi1", "PA11", "PA10", "PA9").unwrap_err();
        assert!(qfn.to_string().contains("sck = \"PA5\""), "{qfn}");
        assert!(!qfn.to_string().contains("PA11"), "{qfn}");
        for (sck, mosi, miso) in [
            ("PB15", "PA9", "PA8"),
            ("PC5", "PC7", "PC6"),
            ("PA5", "PA6", "PA7"),
        ] {
            assert!(spi_route("ch32x035c8t6", "spi1", sck, mosi, miso).is_err());
        }
        assert!(spi_route("ch32x035c8t6", "spi2", "PA5", "PA7", "PA6").is_err());
        let mut r = resolved();
        r.board.chip = "ch32x035c8t6".into();
        r.board.spi.insert(
            "spi1".into(),
            crate::Spi {
                sck: "PA11".into(),
                mosi: "PA10".into(),
                miso: "PA9".into(),
            },
        );
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("pub fn spi1(") && source.contains("peripherals::PA11"));
        r.board.buses.insert(
            "i2c1".into(),
            crate::I2c {
                scl: "PA10".into(),
                sda: "PA11".into(),
                frequency_hz: 100_000,
            },
        );
        assert!(r.validate().is_err(), "SPI and I2C share PA10/PA11");
        r.board.buses.clear();
        r.board.pins.insert(
            "cs".into(),
            crate::NamedPin {
                pin: "PA9".into(),
                active_high: false,
            },
        );
        assert!(r.validate().is_err(), "named pin on MISO");
        r.board.pins.clear();
        r.board.chip = "ch32x035g8u6".into();
        assert!(r.validate().is_err(), "remap 2 is not bonded on QFN28");
        // An empty [spi] table leaves existing board identities unchanged.
        let plain = resolved();
        assert!(!toml::to_string(&plain.board).unwrap().contains("spi"));
    }
    #[test]
    fn usb_pd_reserves_cc_and_bounds_requests() {
        let mut r = resolved();
        r.board.usb_pd = Some(crate::UsbPd { max_mv: 5000 });
        r.validate().unwrap();
        let identity = r.identity().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("USB_PD_MAX_MV: u32 = 5000"));
        r.board.usb_pd = Some(crate::UsbPd { max_mv: 20_000 });
        assert!(r.verify_identity(&identity).is_err());
        for mv in [4999, 20_050, 9001] {
            r.board.usb_pd = Some(crate::UsbPd { max_mv: mv });
            assert!(r.validate().is_err(), "{mv}");
        }
        r.board.usb_pd = Some(crate::UsbPd { max_mv: 9000 });
        r.board.pins.insert(
            "cc".into(),
            crate::NamedPin {
                pin: "PC14".into(),
                active_high: true,
            },
        );
        assert!(r.validate().is_err());
    }
    #[test]
    fn catalog_ch32_pico_resolves() {
        let board = Board::parse(crate::CH32_PICO).unwrap();
        assert_eq!(board.chip, "ch32x035c8t6");
        assert_eq!(board.usb.as_ref().unwrap().supply_mv, 3300);
        assert_eq!(board.usb_pd.as_ref().unwrap().max_mv, 5000);
        assert_eq!(board.pins["status_led"].pin, "PB3");
        let mut r = resolved();
        r.board = board;
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, true).unwrap();
        assert!(source.contains("pub fn usb_console(") && source.contains("Supply::V3_3"));
        assert!(source.contains("pub fn i2c1(") && source.contains("peripherals::PA10"));
        assert!(source.contains("($p:ident, status_led) => { $p.PB3 }"));
    }
    #[test]
    fn boot_button_is_the_d_plus_pull_up_and_runs_before_usb() {
        let mut r = resolved();
        r.board.console.peripheral = "usb-cdc".into();
        r.board.usb = Some(crate::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        r.board.boot_button = Some(crate::BootButton {
            pin: "PC17".into(),
            active_high: true,
        });
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        let hook = source.find("enter_rom_if_boot_held").unwrap();
        assert!(hook < source.find("crash::boot").unwrap());
        assert!(hook < source.find("chip::init(").unwrap());
        r.board.boot_button.as_mut().unwrap().active_high = false;
        assert!(r.validate().is_err());
        r.board.boot_button = Some(crate::BootButton {
            pin: "PA0".into(),
            active_high: true,
        });
        assert!(r.validate().is_err());
        r.board.boot_button = Some(crate::BootButton {
            pin: "PC17".into(),
            active_high: true,
        });
        r.board.usb = None;
        r.board.console.peripheral = "none".into();
        assert!(r.validate().is_err());
    }
    #[test]
    fn cpu_clock_selects_hpre_and_refuses_unservable_combinations() {
        assert_eq!(cpu_clock(48_000_000).unwrap(), "DIV1");
        assert_eq!(cpu_clock(24_000_000).unwrap(), "DIV2");
        assert_eq!(cpu_clock(16_000_000).unwrap(), "DIV3");
        assert_eq!(cpu_clock(8_000_000).unwrap(), "DIV6");
        for hz in [
            12_000_000, 9_600_000, 6_000_000, 3_000_000, 750_000, 187_500,
        ] {
            let error = cpu_clock(hz).unwrap_err().to_string();
            assert!(error.contains("time driver"), "{hz}: {error}");
        }
        for hz in [0, 1, 32_000_000, 96_000_000, 6_857_142] {
            let error = cpu_clock(hz).unwrap_err().to_string();
            assert!(error.contains("divided by"), "{hz}: {error}");
        }
        // The default stays the 48 MHz HSI with no prescaler.
        let r = resolved();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("CPU_HZ: u32 = 48000000"), "{source}");
        assert!(source.contains("Hpre::DIV1 }"), "{source}");
        let mut slow = r.clone();
        slow.board.clocks.cpu_hz = Some(8_000_000);
        slow.validate().unwrap();
        let source = crate::generate::board_source(&slow, false).unwrap();
        assert!(source.contains("CPU_HZ: u32 = 8000000") && source.contains("Hpre::DIV6 }"));
        assert!(slow.verify_identity(&r.identity().unwrap()).is_err());
        // USB FS needs 48 MHz.
        let mut usb = slow.clone();
        usb.board.console.peripheral = "usb-cdc".into();
        usb.board.usb = Some(crate::Usb {
            vid: 0x1209,
            pid: 1,
            supply_mv: 3300,
            ..Default::default()
        });
        let error = usb.validate().unwrap_err().to_string();
        assert!(error.contains("48 MHz"), "{error}");
        usb.board.clocks.cpu_hz = Some(48_000_000);
        usb.validate().unwrap();
        // USB-PD timing exists for 48 and 24 MHz.
        let mut pd = slow.clone();
        pd.board.usb_pd = Some(crate::UsbPd { max_mv: 5000 });
        assert!(pd.validate().unwrap_err().to_string().contains("USB-PD"));
        pd.board.clocks.cpu_hz = Some(24_000_000);
        pd.validate().unwrap();
        // UART consoles need a reachable baud rate.
        let mut uart = slow.clone();
        uart.board.console.peripheral = "usart2".into();
        uart.board.console.tx = "PA2".into();
        uart.board.console.rx = "PA3".into();
        uart.board.upload.reset = Some("manual-isp".into());
        uart.validate().unwrap();
        uart.board.console.baud = 1_000_000;
        assert!(uart.validate().unwrap_err().to_string().contains("baud"));
        uart.board.console.baud = 460_800;
        assert!(uart.validate().is_err(), "8 MHz / 17 is 4 % off 460800");
        uart.board.clocks.cpu_hz = Some(48_000_000);
        uart.validate().unwrap();
    }
    #[test]
    fn option_bytes_offer_pa21_and_change_identity() {
        let mut r = resolved();
        r.board.chip = "ch32x035c8t6".into();
        let plain = r.identity().unwrap();
        assert!(!toml::to_string(&r).unwrap().contains("option_bytes"));
        r.board.pins.insert(
            "button".into(),
            crate::NamedPin {
                pin: "PA21".into(),
                active_high: false,
            },
        );
        let error = r.validate().unwrap_err().to_string();
        assert!(error.contains("reset_pin = \"gpio\""), "{error}");
        r.board.option_bytes = Some(crate::OptionBytes {
            reset_pin: "reset".into(),
        });
        assert!(r.validate().is_err(), "PA21 is still RST");
        let reset = {
            let mut r = r.clone();
            r.board.pins.clear();
            r.identity().unwrap()
        };
        assert_ne!(reset, plain);
        r.board.option_bytes.as_mut().unwrap().reset_pin = "gpio".into();
        r.validate().unwrap();
        assert!(reset_pin_gpio(&r.board));
        assert_eq!(board_pad(&r.board, "PA21").unwrap(), 21);
        assert!(pad("ch32x035c8t6", "PA21").is_err());
        assert!(r.verify_identity(&reset).is_err());
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("($p:ident, button) => { $p.PA21 }"));
        r.board.option_bytes.as_mut().unwrap().reset_pin = "GPIO".into();
        assert!(r.validate().is_err());
        r.board.option_bytes.as_mut().unwrap().reset_pin = "gpio".into();
        r.board.chip = "ch32x035g8u6".into();
        r.board.pins.clear();
        let error = r.validate().unwrap_err().to_string();
        assert!(error.contains("ch32x035c8t6"), "{error}");
        let mut d121 = Board::parse(crate::Q343).unwrap();
        d121.option_bytes = r.board.option_bytes.clone();
        let error = d121.validate().unwrap_err().to_string();
        assert!(error.contains("CH32X035C8T6"), "{error}");
        let catalog = Board::parse(crate::CH32_PICO).unwrap();
        assert!(catalog.option_bytes.is_none() && !reset_pin_gpio(&catalog));
    }
    #[test]
    fn data_partition_follows_the_application() {
        let mut r = resolved();
        let data = |offset, size| Some(crate::MemoryRegion { offset, size });
        r.flash.as_mut().unwrap().filesystem = data(28 * 1024, 1024);
        r.validate().unwrap();
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(source.contains("STORAGE_PARTITION: (u32, u32) = (0x7000, 0x400)"));
        for (offset, size) in [
            (27 * 1024, 2048),
            (28 * 1024 + 16, 256),
            (28 * 1024, 0),
            (FLASH_SIZE - 256, 512),
        ] {
            r.flash.as_mut().unwrap().filesystem = data(offset, size);
            assert!(r.validate().is_err(), "{offset:#x}+{size:#x}");
        }
    }
    #[test]
    fn pioc_reserves_sram_and_guards_the_swd_pads() {
        let mut r = resolved();
        let pico = Board::parse(crate::CH32_PICO).unwrap();
        r.board = pico.clone();
        let before = r.fingerprint().unwrap();
        r.board.pioc = Some(crate::Pioc {
            io0: Some("PC7".into()),
            ..Default::default()
        });
        r.validate().unwrap();
        assert_ne!(
            r.fingerprint().unwrap(),
            before,
            "[pioc] is part of the image identity"
        );
        assert_eq!(ram_size(&r.board), 16 * 1024);
        assert!(memory_x(&r).unwrap().contains("LENGTH = 16384"));
        let source = crate::generate::board_source(&r, false).unwrap();
        assert!(
            source.contains("PIOC_IO0: Option<u8> = Some(71)"),
            "{source}"
        );
        assert!(
            source.contains("Pioc::new(Some($p.PC7.into()), None)"),
            "{source}"
        );
        // PC7 is claimed.
        let mut b = r.board.clone();
        b.pins.insert(
            "x".into(),
            crate::NamedPin {
                pin: "PC7".into(),
                active_high: true,
            },
        );
        assert!(
            b.validate()
                .unwrap_err()
                .to_string()
                .contains("already assigned")
        );
        // SWD pads need the explicit opt-in, and USB ROM entry.
        let mut b = r.board.clone();
        b.pioc = Some(crate::Pioc {
            io0: Some("PC18".into()),
            io1: Some("PC19".into()),
            release_swd: false,
        });
        assert!(
            b.validate()
                .unwrap_err()
                .to_string()
                .contains("release_swd = true")
        );
        b.pioc.as_mut().unwrap().release_swd = true;
        b.validate().unwrap();
        b.upload.reset = Some("manual-isp".into());
        assert!(
            b.validate()
                .unwrap_err()
                .to_string()
                .contains("USB ROM entry")
        );
        let mut b = r.board.clone();
        b.pioc = Some(crate::Pioc {
            io0: Some("PC7".into()),
            io1: None,
            release_swd: true,
        });
        assert!(
            b.validate()
                .unwrap_err()
                .to_string()
                .contains("only for PC18/PC19")
        );
        for (io0, io1) in [
            (Some("PA0"), None),
            (None, Some("PC18")),
            (Some("PC19"), None),
        ] {
            b.pioc = Some(crate::Pioc {
                io0: io0.map(Into::into),
                io1: io1.map(Into::into),
                release_swd: false,
            });
            assert!(b.validate().is_err(), "{io0:?} {io1:?}");
        }
        // QFN28 has no PC7; an empty [pioc] only reserves the SRAM.
        let mut q = resolved();
        q.board.pioc = Some(crate::Pioc {
            io0: Some("PC7".into()),
            ..Default::default()
        });
        assert!(q.validate().unwrap_err().to_string().contains("not bonded"));
        q.board.pioc = Some(crate::Pioc::default());
        q.validate().unwrap();
        q.memory.stack_size = 16 * 1024;
        assert!(q.validate().is_err(), "stack must fit 16 KiB with [pioc]");
    }
    #[test]
    fn flash_budget_is_part_of_image_identity() {
        let r = resolved();
        let image = r.identity().unwrap();
        r.verify_identity(&image).unwrap();
        let mut smaller = r.clone();
        smaller.flash.as_mut().unwrap().application.size = 8192;
        assert!(smaller.verify_identity(&image).is_err());
        let source = crate::generate::board_source(&r, true).unwrap();
        assert!(!source.contains("d121") && !source.contains("PSRAM"));
        assert!(memory_x(&r).unwrap().contains("LENGTH = 28672"));
    }
}
