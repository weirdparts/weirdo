//! Shared host-side board validation and firmware build support.
//! No code from this crate is linked into the target firmware.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

pub mod ag32;
pub mod ch32;
pub mod compose;
pub mod fabric;
pub mod generate;
pub const Q343: &str = include_str!("../../../board-definitions/guition-jc4827q343.toml");
pub const CH32_PICO: &str = include_str!("../../../board-definitions/ch32-pico.toml");
/// The PIOC on Logica's only pins for it. The browser's runtime is built for these.
pub const LOGICA_PIOC: &str = include_str!("../../../board-definitions/logica-pioc.toml");
pub const LOGICA: &str = include_str!("../../../board-definitions/logica.toml");
pub const DIRETTA: &str = include_str!("../../../board-definitions/diretta.toml");
/// A built-in board profile, shared by configuration loading and project setup.
pub struct CatalogBoard {
    /// Stable selector used in project files.
    pub id: &'static str,
    /// Human-readable PCB name.
    pub name: &'static str,
    /// Complete board definition.
    pub definition: &'static str,
}
/// Board profiles shipped with this SDK.
pub const BOARDS: &[CatalogBoard] = &[
    CatalogBoard {
        id: "guition-jc4827q343",
        name: "Guition JC4827Q343",
        definition: Q343,
    },
    CatalogBoard {
        id: "ch32-pico",
        name: "Left Shift Logical ch32-pico (experimental)",
        definition: CH32_PICO,
    },
    CatalogBoard {
        id: "diretta",
        name: "Diretta AG32VF303KCU6 (experimental, SRAM and flash)",
        definition: DIRETTA,
    },
    CatalogBoard {
        id: "logica",
        name: "Logica CH32X035G8U6 (experimental)",
        definition: LOGICA,
    },
];
pub const LOAD: u32 = 0x30043000;
pub const ENTRY: u32 = LOAD + 256;
pub const SRAM_END: u32 = 0x30048000;
pub const TARGET: &str = "riscv32imac-unknown-none-elf";
pub const ID_MAGIC: &[u8] = b"WEIRDO-BOARD-v1:";
pub const RECOVERY_MAGIC: &[u8] = b"WEIRDO-BOOT-PIN-v1";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub schema: u32,
    pub id: String,
    pub chip: String,
    #[serde(default)]
    pub upload: UploadHints,
    #[serde(default)]
    pub clocks: Clocks,
    #[serde(default)]
    pub psram: Psram,
    #[serde(default)]
    pub console: Console,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb: Option<Usb>,
    /// CH32X035 USB-PD sink limits; reserves the CC pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_pd: Option<UsbPd>,
    /// CH32X035 PIOC co-processor pins; reserves its 4 KiB of SRAM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pioc: Option<Pioc>,
    /// CH32X035C8T6 option bytes the firmware relies on; `weirdo flash`
    /// checks the device against them before programming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_bytes: Option<OptionBytes>,
    pub boot_button: Option<BootButton>,
    #[serde(default)]
    pub buses: BTreeMap<String, I2c>,
    /// CH32X035 SPI controllers (`spi1`) and their pins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spi: BTreeMap<String, Spi>,
    #[serde(default)]
    pub pins: BTreeMap<String, NamedPin>,
    pub nor: Option<Nor>,
    pub display: Option<Display>,
    pub touch: Option<Touch>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Usb {
    pub vid: u16,
    pub pid: u16,
    pub supply_mv: u16,
    /// Manufacturer string descriptor; "weird.parts" when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// Product string descriptor; the board id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// CH32X035 HID reports beside the console: keyboard, mouse, consumer, gamepad.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hid: Vec<String>,
    /// CH32X035 USB-MIDI function beside the console.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub midi: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UsbPd {
    /// Highest VBUS voltage the board and anything attached to VBUS tolerate.
    pub max_mv: u32,
}
/// `[pioc]`: the PIOC's pins. IO0 is PC7 (LQFP48) or PC18; IO1 is PC19.
/// PC18/PC19 are the SWD pads and need `release_swd = true`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pioc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io0: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io1: Option<String>,
    /// Accept losing SWD on PC18/PC19 while the PIOC owns them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release_swd: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptionBytes {
    /// `"reset"`: PA21 is the RST input. `"gpio"`: RST is disabled and PA21
    /// is an ordinary pin.
    pub reset_pin: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BootButton {
    pub pin: String,
    pub active_high: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Nor {
    pub route: String,
    pub device: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Clocks {
    pub cpu_hz: Option<u32>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Psram {
    pub max_clock_hz: u32,
    pub regions: BTreeMap<String, MemoryRegion>,
}
impl Default for Psram {
    fn default() -> Self {
        Self {
            max_clock_hz: 100_000_000,
            regions: BTreeMap::new(),
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MemoryRegion {
    pub offset: u32,
    pub size: u32,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UploadHints {
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub reset: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Console {
    pub peripheral: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tx: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rx: String,
    pub baud: u32,
}
impl Default for Console {
    fn default() -> Self {
        Self {
            peripheral: "none".into(),
            tx: String::new(),
            rx: String::new(),
            baud: 115200,
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct I2c {
    pub scl: String,
    pub sda: String,
    pub frequency_hz: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Spi {
    pub sck: String,
    pub mosi: String,
    pub miso: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NamedPin {
    pub pin: String,
    pub active_high: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Touch {
    pub driver: String,
    pub bus: String,
    pub reset: String,
    pub interrupt: String,
    pub address: u8,
    /// Coordinate bounds, independent of a display. Both must be supplied
    /// together; existing panel boards may inherit their display dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u16>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Display {
    pub route: String,
    pub width: u16,
    pub height: u16,
    pub stride_words: u16,
    pub pixel_clock_hz: u32,
    pub hfront: u16,
    pub hback: u16,
    pub hsync: u16,
    pub vfront: u16,
    pub vback: u16,
    pub vsync: u16,
    pub hsync_high: bool,
    pub vsync_high: bool,
    pub clock_phase: u16,
    pub backlight: String,
    pub backlight_active_high: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Memory {
    pub stack_size: u32,
    pub heap_size: u32,
}
impl Default for Memory {
    fn default() -> Self {
        Self {
            stack_size: 4096,
            heap_size: 0,
        }
    }
}
impl Memory {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (4096..=16384).contains(&self.stack_size) && self.stack_size.is_multiple_of(16),
            "stack_size must be 4096..16384 bytes, aligned to 16"
        );
        ensure!(
            self.heap_size.is_multiple_of(16) && self.heap_size < self.stack_bottom() - ENTRY,
            "heap_size must be aligned to 16 and fit the SRAM boot window"
        );
        Ok(())
    }
    pub fn stack_bottom(&self) -> u32 {
        SRAM_END - self.stack_size
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Resolved {
    pub board: Board,
    pub boot: String,
    /// Application executor choice. CPU startup is selected by the HAL `rt`
    /// feature.
    #[serde(rename = "executor")]
    pub runtime: String,
    pub memory: Memory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<FlashLayout>,
    #[serde(default)]
    pub linker_script: Option<String>,
    /// FPGA cores of an AG32 project, with their sources read in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fabric: Option<fabric::Fabric>,
}
/// Cargo target for a firmware build, also usable before wiring is complete.
/// Diretta SRAM faults on LR/SC. Compile the Embassy executor for IMC so its
/// queues use the single-hart critical-section implementation.
pub fn firmware_target(chip: &str, runtime: &str) -> &'static str {
    if ch32::is_chip(chip) {
        ch32::TARGET
    } else if ag32::is_chip(chip) {
        if runtime == "embassy" {
            "riscv32imc-unknown-none-elf"
        } else {
            ag32::TARGET
        }
    } else {
        TARGET
    }
}

impl Resolved {
    pub fn target(&self) -> &'static str {
        firmware_target(&self.board.chip, &self.runtime)
    }

    /// How to upload again once a saved program without USB runs. The computer
    /// can't restart such a board into its loader. `None` if it has USB, or if
    /// uploads don't go through USB. A CH32 program can leave USB off even on
    /// a board that has it, so the caller says whether it starts it.
    pub fn manual_upload(&self, program_starts_usb: bool) -> Option<&'static str> {
        if ch32::is_chip(&self.board.chip) {
            return (!program_starts_usb).then_some(
                "hold BOOT while plugging in USB. A board without a BOOT button needs an SWD programmer",
            );
        }
        let saved = matches!(self.boot.as_str(), ag32::BOOT_USB | ag32::BOOT_USB_PACKED);
        let usb = self
            .fabric
            .as_ref()
            .is_some_and(|fabric| fabric::usb_core(fabric).is_some());
        (saved && !usb).then_some(
            "press RESET twice within half a second. If the board's USB loader was erased, you need an SWD programmer",
        )
    }

    /// Second stages share the RAM execution contract. Persistent recovery and
    /// storage access belong to their separately validated SRAM first stage.
    pub fn application(&self) -> Self {
        let mut config = self.clone();
        if let Some(fabric) = &mut config.fabric {
            fabric.files.clear();
        }
        if !ch32::is_chip(&config.board.chip) && !ag32::is_chip(&config.board.chip) {
            config.boot = "d121-rom-sram".into();
        }
        config
    }
    pub fn validate(&self) -> Result<()> {
        self.board.validate()?;
        ensure!(
            self.fabric.is_none() || ag32::is_chip(&self.board.chip),
            "[fabric] needs an AG32 board; {} has no FPGA fabric",
            self.board.chip
        );
        if ch32::is_chip(&self.board.chip) {
            return ch32::validate_resolved(self);
        }
        if ag32::is_chip(&self.board.chip) {
            return ag32::validate_resolved(self);
        }
        self.memory.validate()?;
        if let Some(flash) = &self.flash {
            ensure!(
                self.board.nor.is_some(),
                "flash partitions require a NOR definition"
            );
            flash.validate()?;
        }
        ensure!(
            self.boot != "d121-spi-nor" || self.board.nor.is_some(),
            "SPI NOR boot requires a NOR definition"
        );
        ensure!(
            self.boot != "d121-spi-nor" || self.board.boot_button.is_some(),
            "persistent boot requires a boot_button recovery definition"
        );
        ensure!(
            matches!(self.boot.as_str(), "d121-rom-sram" | "d121-spi-nor"),
            "unsupported boot method {}; use d121-rom-sram or d121-spi-nor",
            self.boot
        );
        ensure!(
            matches!(self.runtime.as_str(), "embassy" | "none"),
            "unsupported executor {}; use embassy or none",
            self.runtime
        );
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<[u8; 32]> {
        self.validate()?;
        // Port and USB bridge selection cannot alter firmware hardware identity.
        let mut hardware = self.clone();
        hardware.board.upload = UploadHints::default();
        // Nor do the files of a circuit beside its sources.
        if let Some(fabric) = &mut hardware.fabric {
            fabric.files.clear();
        }
        Ok(Sha256::digest(toml::to_string(&hardware)?.as_bytes()).into())
    }
    pub fn identity(&self) -> Result<Vec<u8>> {
        let mut bytes = ID_MAGIC.to_vec();
        bytes.extend(self.fingerprint()?);
        Ok(bytes)
    }
    pub fn verify_identity(&self, payload: &[u8]) -> Result<()> {
        let positions: Vec<_> = payload
            .windows(ID_MAGIC.len())
            .enumerate()
            .filter_map(|(i, w)| (w == ID_MAGIC).then_some(i))
            .collect();
        ensure!(
            positions.len() == 1,
            "image must contain exactly one weirdo board identity; rebuild with weird-board-config"
        );
        let i = positions[0];
        let expected = self.identity()?;
        ensure!(
            payload.get(i..i + expected.len()) == Some(expected.as_slice()),
            "image board/memory configuration does not match the selected environment; rebuild it"
        );
        ensure!(
            self.boot != "d121-spi-nor"
                || payload
                    .windows(RECOVERY_MAGIC.len())
                    .any(|w| w == RECOVERY_MAGIC),
            "persistent image lacks the early BOOT-pin recovery hook; rebuild it"
        );
        Ok(())
    }
}
/// Explicit application-owned NOR regions. The two ROM slots remain reserved.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FlashLayout {
    pub application: MemoryRegion,
    pub filesystem: Option<MemoryRegion>,
}
impl FlashLayout {
    pub fn validate(&self) -> Result<()> {
        let profile = weird_chip_config::nor::Profile::P25q128;
        for region in core::iter::once(&self.application).chain(self.filesystem.iter()) {
            ensure!(
                region.offset >= 0x40000
                    && region.size > 0
                    && region.offset.is_multiple_of(profile.erase_size())
                    && region.size.is_multiple_of(profile.erase_size())
                    && region
                        .offset
                        .checked_add(region.size)
                        .is_some_and(|end| end <= profile.capacity()),
                "flash partitions must be nonempty, sector-aligned, inside NOR and outside both ROM slots"
            );
        }
        if let Some(fs) = &self.filesystem {
            ensure!(
                self.application.offset + self.application.size <= fs.offset
                    || fs.offset + fs.size <= self.application.offset,
                "application and filesystem flash partitions overlap"
            );
        }
        Ok(())
    }
}
pub fn pin(pin: &str) -> Result<(char, u8)> {
    let bytes = pin.as_bytes();
    ensure!(
        bytes.len() >= 3 && bytes[0] == b'P' && (b'A'..=b'E').contains(&bytes[1]),
        "invalid pin {pin}"
    );
    let number: u8 = pin[2..]
        .parse()
        .with_context(|| format!("invalid pin {pin}"))?;
    ensure!(
        pin == format!("P{}{number}", bytes[1] as char),
        "pin must use canonical spelling: {pin}"
    );
    ensure!(
        number < [12, 12, 8, 28, 20][(bytes[1] - b'A') as usize],
        "pin outside D121 logical GPIO range: {pin}"
    );
    Ok((bytes[1] as char, number))
}
fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}
impl Board {
    /// Resolve touch coordinates without requiring a display controller owner.
    pub fn touch_bounds(&self) -> Result<(u16, u16)> {
        let t = self
            .touch
            .as_ref()
            .context("no touch controller configured")?;
        let (width, height) = match (t.width, t.height) {
            (Some(width), Some(height)) => (width, height),
            (None, None) => self
                .display
                .as_ref()
                .map(|d| (d.width, d.height))
                .context("touch needs width and height when no display is configured")?,
            _ => bail!("touch width and height must be specified together"),
        };
        ensure!(width > 0 && height > 0, "touch dimensions must be nonzero");
        Ok((width, height))
    }
    pub fn parse(text: &str) -> Result<Self> {
        let b: Self = toml::from_str(text)?;
        b.validate()?;
        Ok(b)
    }
    pub fn load(selection: &str, root: &Path) -> Result<Self> {
        let (value, _) = compose::board(selection, root)?;
        let board: Self = value.try_into()?;
        board.validate()?;
        Ok(board)
    }
    pub fn psram_bytes(&self) -> u32 {
        if ch32::is_chip(&self.chip) || ag32::is_chip(&self.chip) {
            return 0;
        }
        if self.chip == "d121bbv" {
            weird_chip_config::d121::Part::D121Bbv.psram_bytes() as u32
        } else {
            weird_chip_config::d121::Part::D121Bav.psram_bytes() as u32
        }
    }
    pub fn target(&self) -> &'static str {
        firmware_target(&self.chip, "none")
    }
    pub fn uart(&self) -> usize {
        self.console.peripheral[4..]
            .parse()
            .expect("validated UART")
    }
    pub fn validate(&self) -> Result<()> {
        if ch32::is_chip(&self.chip) {
            return ch32::validate_board(self);
        }
        if ag32::is_chip(&self.chip) {
            return ag32::validate_board(self);
        }
        ensure!(self.recovery.is_none(), "D121 recovery uses boot_button");
        ensure!(
            self.usb.is_none() && self.usb_pd.is_none(),
            "D121 USB device and USB-PD support are not implemented"
        );
        ensure!(
            self.option_bytes.is_none(),
            "[option_bytes] is only defined for CH32X035C8T6"
        );
        ensure!(
            self.spi.is_empty(),
            "D121 [spi] declarations are not implemented; open SPI at run time"
        );
        ensure!(self.pioc.is_none(), "[pioc] is a CH32X035 peripheral");
        if let Some(button) = &self.boot_button {
            pin(&button.pin)?;
        }
        ensure!(self.schema == 1, "unsupported board schema {}", self.schema);
        ensure!(identifier(&self.id), "invalid board id");
        ensure!(
            matches!(self.chip.as_str(), "d121bav" | "d121bbv"),
            "unsupported chip {}",
            self.chip
        );
        ensure!(
            self.upload.vid.is_some() == self.upload.pid.is_some(),
            "USB hints need both vid and pid"
        );
        ensure!(
            self.upload
                .reset
                .as_deref()
                .is_none_or(|r| r == "manual-boot-reset"),
            "only manual-boot-reset is implemented"
        );
        let (tx, rx) = match self.console.peripheral.as_str() {
            "uart0" => ("PA0", "PA1"),
            "uart1" => ("PA2", "PA3"),
            "uart2" => ("PA4", "PA5"),
            "uart3" => ("PB10", "PB11"),
            _ => bail!("unsupported console peripheral"),
        };
        ensure!(
            self.console.tx == tx && self.console.rx == rx,
            "unsupported {} pin route; HAL supports {tx}/{rx}",
            self.console.peripheral
        );
        ensure!(
            (1200..=3_000_000).contains(&self.console.baud),
            "invalid console baud"
        );
        ensure!(
            self.clocks
                .cpu_hz
                .is_none_or(|hz| weird_chip_config::d121::clock::cpu_plan(hz).is_some()),
            "CPU clock needs an exact 24..400 MHz integer PLL plan"
        );
        ensure!(
            (50_000_000..=100_000_000).contains(&self.psram.max_clock_hz),
            "PSRAM maximum clock must be 50..100 MHz"
        );
        let mut regions: Vec<_> = self.psram.regions.iter().collect();
        regions.sort_by_key(|(_, r)| r.offset);
        let mut end = 0;
        for (name, r) in regions {
            ensure!(
                identifier(name)
                    && !name.contains('-')
                    && name.as_bytes()[0].is_ascii_lowercase()
                    && ![
                        "self",
                        "type",
                        "mod",
                        "loop",
                        "fn",
                        "struct",
                        "pub",
                        "super",
                        "crate",
                        "ref",
                        "match",
                        "move",
                        "async",
                        "await",
                        "use",
                        "const",
                        "static",
                        "let",
                        "mut",
                        "in",
                        "where",
                        "return",
                        "impl",
                        "trait",
                        "enum",
                        "dyn",
                        "for",
                        "while",
                        "break",
                        "continue",
                        "else",
                        "if",
                        "extern",
                        "unsafe",
                        "as",
                        "true",
                        "false",
                        "remaining"
                    ]
                    .contains(&name.as_str()),
                "invalid PSRAM region name {name}"
            );
            ensure!(
                r.size > 0 && r.offset.is_multiple_of(64) && r.size.is_multiple_of(64),
                "PSRAM region {name} must have nonzero size and 64-byte alignment"
            );
            ensure!(
                r.offset >= end,
                "PSRAM region {name} overlaps another region"
            );
            end = r
                .offset
                .checked_add(r.size)
                .context("PSRAM region overflow")?;
            ensure!(
                end <= self.psram_bytes(),
                "PSRAM region {name} exceeds chip capacity"
            );
        }
        let mut owners = BTreeMap::new();

        let mut claim = |p: &str, owner: &str| -> Result<()> {
            pin(p)?;
            if let Some(previous) = owners.insert(p.to_owned(), owner.to_owned()) {
                bail!("pin {p} conflicts: {previous} and {owner}");
            }
            Ok(())
        };
        claim(tx, "console TX")?;
        claim(rx, "console RX")?;
        for (name, bus) in &self.buses {
            let routes: &[(&str, &str)] = match name.as_str() {
                "i2c0" => &[("PA0", "PA1"), ("PA8", "PA9")],
                "i2c1" => &[
                    ("PA2", "PA3"),
                    ("PC4", "PC5"),
                    ("PD2", "PD3"),
                    ("PD4", "PD5"),
                ],
                _ => bail!("unsupported bus {name}"),
            };
            ensure!(
                routes.contains(&(bus.scl.as_str(), bus.sda.as_str())),
                "unsupported {name} pin route"
            );
            ensure!(
                bus.frequency_hz == 100000,
                "D121 I2C currently supports only 100000 Hz"
            );
            claim(&bus.scl, name)?;
            claim(&bus.sda, name)?;
        }
        let mut names = BTreeSet::new();
        for (name, p) in &self.pins {
            ensure!(
                identifier(name)
                    && !name.contains('-')
                    && name.as_bytes()[0].is_ascii_lowercase()
                    && names.insert(name.to_uppercase())
                    && names.insert(format!("{}_ACTIVE_HIGH", name.to_uppercase())),
                "invalid or colliding named pin {name}"
            );
            claim(&p.pin, name)?;
        }
        if let Some(n) = &self.nor {
            ensure!(
                n.route == "qspi0-pb0-pb5" && n.device == "p25q128",
                "supported NOR profile: p25q128 on qspi0-pb0-pb5"
            );
            for i in 0..6 {
                claim(&format!("PB{i}"), "QSPI NOR")?;
            }
        }
        if let Some(t) = &self.touch {
            self.touch_bounds()?;
            ensure!(
                t.driver == "gt911" && self.buses.contains_key(&t.bus),
                "touch requires gt911 and a declared I2C bus"
            );
            ensure!(
                matches!(t.address, 0x5d | 0x14),
                "GT911 address must be 0x5d or 0x14"
            );
            claim(&t.reset, "touch reset")?;
            claim(&t.interrupt, "touch interrupt")?;
        }
        if let Some(d) = &self.display {
            ensure!(
                matches!(d.route.as_str(), "rgb565-high" | "rgb565-low" | "rgb888"),
                "display route must be rgb565-high, rgb565-low, or rgb888"
            );
            ensure!(
                d.width > 0
                    && d.height > 0
                    && d.width <= 1024
                    && d.height <= 768
                    && d.stride_words >= d.width
                    && d.stride_words <= 0x3fff,
                "invalid display dimensions/stride"
            );
            ensure!(
                d.hsync > 0
                    && d.vsync > 0
                    && d.hsync <= 0x7ff
                    && d.vsync <= 0x7ff
                    && [d.hfront, d.hback, d.vfront, d.vback]
                        .iter()
                        .all(|n| *n <= 0x1fff),
                "invalid display porches/sync"
            );
            ensure!(
                u32::from(d.width) + u32::from(d.hfront) + u32::from(d.hback) + u32::from(d.hsync)
                    <= 0x1fff
                    && u32::from(d.height)
                        + u32::from(d.vfront)
                        + u32::from(d.vback)
                        + u32::from(d.vsync)
                        <= 0x1fff,
                "display timing total out of range"
            );
            ensure!(
                (1..=100_000_000).contains(&d.pixel_clock_hz),
                "invalid pixel clock"
            );
            ensure!(
                [0, 90, 180, 270].contains(&d.clock_phase),
                "invalid display clock phase"
            );
            ensure!(
                u32::from(d.stride_words) * u32::from(d.height) * 4 <= self.psram_bytes(),
                "two framebuffers exceed chip PSRAM"
            );
            let pins: Vec<u8> = match d.route.as_str() {
                "rgb565-low" => (8..28).collect(),
                "rgb888" => (0..28).collect(),
                _ => (0..16).chain(24..28).collect(),
            };
            for n in pins {
                claim(&format!("PD{n}"), "RGB output")?;
            }
            claim(&d.backlight, "backlight")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Connection {
    pub port: Option<String>,
    pub serial: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    /// Project-wide toolchain selection, copied by ProjectFile::select.
    #[serde(skip)]
    pub toolchain: Toolchain,
    /// Put the debugger in the program, for the IDE to stop and step it.
    #[serde(skip)]
    pub debug: bool,
    #[serde(default)]
    pub framework: Framework,
    #[serde(default)]
    pub experimental: bool,
    pub source_dir: Option<PathBuf>,
    #[serde(default)]
    pub board: String,
    pub board_overrides: Option<toml::Table>,
    #[serde(default = "runtime", rename = "executor")]
    pub runtime: String,
    #[serde(default)]
    pub boot: String,
    #[serde(default)]
    pub memory: Memory,
    pub flash: Option<FlashLayout>,
    #[serde(default)]
    pub upload: Connection,
    pub manifest_path: Option<PathBuf>,
    pub linker_script: Option<PathBuf>,
    /// FPGA cores; AG32 only.
    pub fabric: Option<fabric::Fabric>,
    /// Put the pin recorder in the program, for Capture in the IDE; CH32 only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capture: bool,
    /// Let the IDE change the PIOC's program while the board runs; CH32 only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
    pub bin: Option<String>,
    pub example: Option<String>,
    #[serde(default)]
    pub features: Vec<String>,
    /// Foreign-runtime packages. Rust packages belong in Cargo.toml.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub libraries: BTreeMap<String, Library>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub version: Option<String>,
    pub path: Option<PathBuf>,
    pub url: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Framework {
    #[default]
    Rust,
    Arduino,
    Micropython,
}
fn runtime() -> String {
    "embassy".into()
}
fn boot() -> String {
    "d121-rom-sram".into()
}
/// An immutable, tested set of host tools and target headers.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Toolchain {
    pub version: String,
}
impl Default for Toolchain {
    fn default() -> Self {
        Self {
            version: "2026.10.31".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFile {
    #[serde(default)]
    pub toolchain: Toolchain,
    pub schema: Option<u32>,
    pub default_env: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, Environment>,
}
impl ProjectFile {
    pub fn parse(text: &str) -> Result<Self> {
        let p: Self = compose::project(text)?.try_into()?;
        ensure!(p.schema == Some(1), "projects require schema = 1");
        ensure!(!p.env.is_empty(), "add a named [env.NAME] to weird.toml");
        for name in p.env.keys() {
            ensure!(identifier(name), "invalid environment name {name}");
        }
        for environment in p.env.values() {
            ensure!(
                environment.framework != Framework::Rust || environment.libraries.is_empty(),
                "Rust libraries belong in Cargo.toml, not weird.toml"
            );
            for (name, source) in &environment.libraries {
                ensure!(
                    !name.is_empty()
                        && !name.starts_with('-')
                        && !name.chars().any(char::is_control),
                    "invalid library name {name:?}"
                );
                ensure!(
                    source.path.is_none() || (source.url.is_none() && source.version.is_none()),
                    "library {name}: path cannot be combined with url or version"
                );
                ensure!(
                    source.version.as_ref().is_none_or(|s| !s.is_empty()),
                    "library {name}: version cannot be empty"
                );
            }
        }
        if let Some(name) = &p.default_env {
            ensure!(p.env.contains_key(name), "unknown default_env {name}");
        }
        Ok(p)
    }
    pub fn select(&self, selected: Option<&str>) -> Result<(String, Environment)> {
        if self.env.is_empty() {
            // No manifest was discovered. Standalone board commands still
            // supply their hardware explicitly through --board.
            ensure!(
                selected.is_none(),
                "no weird.toml found for this environment"
            );
            return Ok((
                "default".into(),
                Environment {
                    toolchain: self.toolchain.clone(),
                    debug: false,
                    framework: Framework::Rust,
                    experimental: false,
                    source_dir: None,
                    board: String::new(),
                    board_overrides: None,
                    runtime: runtime(),
                    boot: boot(),
                    memory: Memory::default(),
                    flash: None,
                    upload: Connection::default(),
                    manifest_path: None,
                    linker_script: None,
                    fabric: None,
                    capture: false,
                    live: false,
                    bin: None,
                    example: None,
                    features: vec![],
                    libraries: BTreeMap::new(),
                },
            ));
        }
        let name = selected
            .or(self.default_env.as_deref())
            .or_else(|| (self.env.len() == 1).then(|| self.env.keys().next().unwrap().as_str()))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "select --env; project has multiple environments and no default_env"
                )
            })?;
        let mut environment = self
            .env
            .get(name)
            .with_context(|| format!("unknown environment {name}"))?
            .clone();
        environment.toolchain = self.toolchain.clone();
        Ok((name.to_owned(), environment))
    }
}
pub fn discover(start: &Path) -> Result<(PathBuf, ProjectFile)> {
    for p in start.ancestors() {
        let path = p.join("weird.toml");
        if path.is_file() {
            return Ok((
                p.to_owned(),
                ProjectFile::parse(&fs::read_to_string(&path)?)?,
            ));
        }
    }
    Ok((start.to_owned(), ProjectFile::default()))
}
pub fn resolve(root: &Path, environment: &Environment) -> Result<Resolved> {
    ensure!(
        !environment.board.is_empty(),
        "select --board or set a board in weird.toml"
    );
    let (board, _) = compose::board(&environment.board, root)?;
    resolve_definition(root, environment, board)
}

/// Resolve a complete in-memory board document using the same checks as a file.
/// This entry point does not read linker scripts, inherited files or HDL sources.
pub fn resolve_snapshot(environment: &Environment, text: &str) -> Result<Resolved> {
    ensure!(
        environment.linker_script.is_none()
            && environment
                .fabric
                .as_ref()
                .is_none_or(|fabric| fabric.cores.values().all(|core| core.source.is_none())),
        "external sources require the filesystem resolver"
    );
    resolve_definition(Path::new("."), environment, toml::from_str(text)?)
}

/// Resolve a complete in-memory board document and the project's Verilog
/// files, by project path.
pub fn resolve_files(
    environment: &Environment,
    text: &str,
    files: &BTreeMap<String, String>,
) -> Result<Resolved> {
    ensure!(
        environment.linker_script.is_none(),
        "external sources require the filesystem resolver"
    );
    resolve_with(
        Path::new("."),
        environment,
        toml::from_str(text)?,
        &|source: &Path| {
            files
                .get(&source.to_string_lossy().replace('\\', "/"))
                .cloned()
                .with_context(|| format!("no such project file: {}", source.display()))
        },
        &|| files.clone(),
    )
}

fn resolve_definition(
    root: &Path,
    environment: &Environment,
    board: toml::Value,
) -> Result<Resolved> {
    resolve_with(
        root,
        environment,
        board,
        &|source: &Path| {
            let path = root.join(source);
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
        },
        &|| fabric::project_files(root, environment.fabric.as_ref()),
    )
}

fn resolve_with(
    root: &Path,
    environment: &Environment,
    mut board: toml::Value,
    read: &dyn Fn(&Path) -> Result<String>,
    verilog: &dyn Fn() -> BTreeMap<String, String>,
) -> Result<Resolved> {
    if let Some(overrides) = &environment.board_overrides {
        compose::merge(&mut board, toml::Value::Table(overrides.clone()));
    }
    let mut fabric = environment.fabric.clone();
    if let Some(fabric) = &mut fabric {
        fabric.read_sources(read, &verilog())?;
    }
    let board: Board = board.try_into()?;
    let boot = if !environment.boot.is_empty() {
        environment.boot.clone()
    } else if ag32::is_chip(&board.chip) && board == Board::parse(DIRETTA)? {
        ag32::BOOT_USB_SRAM.into()
    } else {
        boot()
    };
    let r = Resolved {
        fabric,
        board,
        boot,
        runtime: environment.runtime.clone(),
        memory: environment.memory.clone(),
        flash: environment.flash.clone(),
        linker_script: environment
            .linker_script
            .as_ref()
            .map(|p| compose::linker(&root.join(p)).map(|v| v.0))
            .transpose()?,
    };
    r.validate()?;
    ensure!(
        r.boot != ag32::BOOT_USB_PACKED || environment.framework == Framework::Micropython,
        "packed USB layout is reserved for Diretta MicroPython"
    );
    if ag32::is_chip(&r.board.chip) && environment.framework != Framework::Rust {
        ensure!(
            matches!(
                (environment.framework, r.boot.as_str()),
                (Framework::Arduino, ag32::BOOT_USB)
                    | (Framework::Micropython, ag32::BOOT_USB_PACKED)
            ),
            "use weirdo flash with the matching Diretta runtime layout"
        );
        ag32::runtime_connections(&r)?;
    }
    ensure!(
        !ch32::is_chip(&r.board.chip) || environment.experimental,
        "CH32X035 support requires experimental = true"
    );
    ensure!(
        !ag32::is_chip(&r.board.chip) || environment.experimental,
        "AG32 support requires experimental = true"
    );
    ensure!(
        !ch32::is_chip(&r.board.chip) || environment.framework != Framework::Micropython,
        ch32::MICROPYTHON_UNAVAILABLE
    );
    if environment.capture {
        ensure!(
            !ag32::is_chip(&r.board.chip),
            "capture = true records the pins of a CH32X035. On Diretta, name the signals in [fabric.capture]"
        );
        ensure!(
            ch32::is_chip(&r.board.chip),
            "capture = true needs a CH32X035 board"
        );
        ensure!(
            r.board.usb.is_some(),
            "capture = true needs the USB console, which sends the recording"
        );
    }
    if environment.live {
        ensure!(
            ch32::is_chip(&r.board.chip) && r.board.pioc.is_some(),
            "live = true needs a CH32X035 board with [pioc]"
        );
        ensure!(
            r.board.usb.is_some(),
            "live = true needs the USB console, which brings the program"
        );
    }
    Ok(r)
}

/// Linker arguments that put the IDE's tools in a program for `chip`.
pub fn tool_symbols(environment: &Environment, chip: &str) -> Vec<String> {
    if ch32::is_chip(chip) {
        ch32::tool_symbols(environment)
    } else if ag32::is_chip(chip) && environment.debug {
        ag32::DEBUG_SYMBOLS.map(str::to_owned).to_vec()
    } else {
        Vec::new()
    }
}

/// Called from an application build.rs. Emits board.rs and a checked linker script.
/// The application must expose exact chip features named d121bav / d121bbv.
pub fn configure() -> Result<()> {
    println!("cargo:rustc-check-cfg=cfg(weird_boot_recovery)");
    println!("cargo:rustc-check-cfg=cfg(weird_storage)");
    println!("cargo:rustc-check-cfg=cfg(weird_usb_pd)");
    println!("cargo:rustc-check-cfg=cfg(weird_pioc)");
    println!("cargo:rustc-check-cfg=cfg(weird_pioc_pc7)");
    println!("cargo:rustc-check-cfg=cfg(weird_reset_pin_gpio)");
    println!("cargo:rerun-if-env-changed=WEIRDO_CONFIG");
    println!("cargo:rerun-if-env-changed=WEIRDO_ENV");
    let resolved = if let Some(path) = env::var_os("WEIRDO_CONFIG") {
        let path = PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        toml::from_str::<Resolved>(&fs::read_to_string(path)?)?
    } else {
        let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
        let (root, p) = discover(&manifest)?;
        println!(
            "cargo:rerun-if-changed={}",
            root.join("weird.toml").display()
        );
        let (_, e) = p.select(env::var("WEIRDO_ENV").ok().as_deref())?;
        for path in compose::board(&e.board, &root)?.1 {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        if let Some(path) = &e.linker_script {
            for file in compose::linker(&root.join(path))?.1 {
                println!("cargo:rerun-if-changed={}", file.display());
            }
        }
        if let Some(fabric) = &e.fabric {
            let sources = fabric
                .cores
                .values()
                .filter_map(|core| core.source.as_deref());
            for source in sources.chain([Path::new("fabric")]) {
                println!("cargo:rerun-if-changed={}", root.join(source).display());
            }
        }
        resolve(&root, &e)?
    };
    resolved.validate()?;
    if resolved.boot == "d121-spi-nor" {
        println!("cargo:rustc-cfg=weird_boot_recovery");
    }
    for chip in ["d121bav", "d121bbv"]
        .iter()
        .chain(ch32::CHIPS)
        .chain(ag32::CHIPS)
    {
        ensure!(
            env::var_os(format!("CARGO_FEATURE_{}", chip.to_uppercase())).is_some()
                == (*chip == resolved.board.chip),
            "Cargo chip features must select exactly {}; use weirdo build or set matching features",
            resolved.board.chip
        );
    }
    ensure!(
        env::var("TARGET")? == resolved.target(),
        "board requires target {}",
        resolved.target()
    );
    let output = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(
        output.join("board.rs"),
        generate::board_source(&resolved, true)?,
    )?;
    if ch32::is_chip(&resolved.board.chip) {
        // Generated board.rs has `storage()` only with a data partition.
        if resolved
            .flash
            .as_ref()
            .is_some_and(|f| f.filesystem.is_some())
        {
            println!("cargo:rustc-cfg=weird_storage");
        }
        if resolved.board.usb_pd.is_some() {
            println!("cargo:rustc-cfg=weird_usb_pd");
        }
        if let Some(pioc) = &resolved.board.pioc {
            println!("cargo:rustc-cfg=weird_pioc");
            if pioc.io0.as_deref() == Some("PC7") {
                println!("cargo:rustc-cfg=weird_pioc_pc7");
            }
        }
        if ch32::reset_pin_gpio(&resolved.board) {
            println!("cargo:rustc-cfg=weird_reset_pin_gpio");
        }
        fs::write(output.join("memory.x"), ch32::memory_x(&resolved)?)?;
        fs::write(output.join("weirdo.x"), ch32::identity_linker(&resolved))?;
        println!("cargo:rustc-link-search={}", output.display());
        println!("cargo:rustc-link-arg=-Tlink.x");
        println!("cargo:rustc-link-arg=-Tweirdo.x");
        return Ok(());
    }
    fs::write(output.join("link.x"), generate::resolved_linker(&resolved)?)?;
    println!("cargo:rustc-link-search={}", output.display());
    println!("cargo:rustc-link-arg=-Tlink.x");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolchain_is_project_wide_and_does_not_change_board_identity() {
        let text = "schema = 1\n[toolchain]\nversion = 'test-release'\n[env.a]\nboard = 'guition-jc4827q343'\n[env.b]\nextends = 'a'\n";
        let file = ProjectFile::parse(text).unwrap();
        for name in ["a", "b"] {
            let (_, config) = file.select(Some(name)).unwrap();
            assert_eq!(config.toolchain.version, "test-release");
            let before = resolve(Path::new("."), &config)
                .unwrap()
                .fingerprint()
                .unwrap();
            let mut changed = config;
            changed.toolchain.version = "another-release".into();
            assert_eq!(
                before,
                resolve(Path::new("."), &changed)
                    .unwrap()
                    .fingerprint()
                    .unwrap()
            );
        }
        assert!(ProjectFile::parse(&text.replace("version =", "versoin =")).is_err());
    }
    fn resolved() -> Resolved {
        Resolved {
            board: Board::parse(Q343).unwrap(),
            boot: boot(),
            runtime: runtime(),
            memory: Memory::default(),
            flash: None,
            linker_script: None,
            fabric: None,
        }
    }
    #[test]
    fn board_rejects_invalid_routes_conflicts_and_unknown_options() {
        let mut b = resolved().board;
        b.console.tx = "PE12".into();
        assert!(b.validate().unwrap_err().to_string().contains("route"));
        let mut b = resolved().board;
        b.touch.as_mut().unwrap().reset = "PD0".into();
        assert!(b.validate().unwrap_err().to_string().contains("conflicts"));
        let mut b = resolved().board;
        b.pins.insert(
            "led".into(),
            NamedPin {
                pin: "PA12".into(),
                active_high: true,
            },
        );
        assert!(b.validate().is_err());
        assert!(Board::parse(&Q343.replace("chip =", "chip_typo =")).is_err());
        assert!(Board::parse(&Q343.replace("schema = 1", "schema = 2")).is_err());
        assert!(Board::parse(&Q343.replace("100000", "400000")).is_err());
    }
    #[test]
    fn memory_and_boot_limits_are_not_user_expandable() {
        for stack_size in [0, 4095, 4097, 16385, u32::MAX] {
            assert!(
                Memory {
                    stack_size,
                    heap_size: 0
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            Memory {
                stack_size: 4096,
                heap_size: 16384
            }
            .validate()
            .is_err()
        );
        assert!(
            Memory {
                stack_size: 8192,
                heap_size: 512
            }
            .validate()
            .is_ok()
        );
        let mut r = resolved();
        r.boot = "flash".into();
        assert!(r.validate().is_err());
        let mut r = resolved();
        r.runtime = "micropython".into();
        assert!(r.validate().is_err());
        assert_eq!(resolved().board.psram_bytes(), 4 * 1024 * 1024);
        let mut r = resolved();
        r.board.chip = "d121bbv".into();
        assert_eq!(r.board.psram_bytes(), 8 * 1024 * 1024);
    }
    #[test]
    fn executor_is_the_only_supported_config_key() {
        let text = toml::to_string(&resolved()).unwrap();
        assert!(text.contains("executor ="));
        assert!(toml::from_str::<Resolved>(&text.replace("executor =", "runtime =")).is_err());
        let mut bare: Resolved = toml::from_str(&text).unwrap();
        bare.runtime = "none".into();
        bare.validate().unwrap();
        assert_ne!(
            bare.fingerprint().unwrap(),
            resolved().fingerprint().unwrap()
        );
    }
    #[test]
    fn identity_changes_for_wiring_and_memory_not_host_adapter() {
        let r = resolved();
        let id = r.identity().unwrap();
        r.verify_identity(&id).unwrap();
        let mut changed = r.clone();
        changed.board.display.as_mut().unwrap().backlight = "PE13".into();
        assert!(changed.verify_identity(&id).is_err());
        let mut changed = r.clone();
        changed.memory.stack_size = 8192;
        assert!(changed.verify_identity(&id).is_err());
        let mut changed = r.clone();
        changed.board.upload.vid = Some(1);
        assert_eq!(changed.identity().unwrap(), id);
        assert!(r.verify_identity(b"unmarked image").is_err());
        assert!(r.verify_identity(&[id.clone(), id].concat()).is_err());
    }
    #[test]
    fn projects_require_named_environments() {
        let text = r#"schema=1
[env.a]
board="guition-jc4827q343"
[env.b]
board="boards/custom.toml"
[env.b.memory]
stack_size=8192
"#;
        let p = ProjectFile::parse(text).unwrap();
        assert!(p.select(None).is_err());
        assert_eq!(p.select(Some("b")).unwrap().1.memory.stack_size, 8192);
        assert!(p.select(Some("typo")).is_err());
        assert!(ProjectFile::parse(&format!("board=\"old\"\n{text}")).is_err());
        assert!(ProjectFile::parse(&format!("default_env=\"missing\"\n{text}")).is_err());
        assert!(ProjectFile::parse("board='guition-jc4827q343'").is_err());
        assert!(ProjectFile::parse("schema=1").is_err());
        assert!(ProjectFile::parse("schema=1\n[env.a]\nboard='logica'\nruntime='none'").is_err());
    }
    #[test]
    fn touch_bounds_are_independent_of_display_ownership() {
        let mut r = resolved();
        assert_eq!(r.board.touch_bounds().unwrap(), (480, 272));
        r.board.display = None;
        assert!(
            r.validate()
                .unwrap_err()
                .to_string()
                .contains("width and height")
        );
        let touch = r.board.touch.as_mut().unwrap();
        touch.width = Some(640);
        assert!(r.validate().is_err());
        r.board.touch.as_mut().unwrap().height = Some(480);
        r.validate().unwrap();
        let source = generate::board_source(&r, false).unwrap();
        assert!(source.contains("pub const WIDTH: u16 = 640;"));
        assert!(source.contains("pub const HEIGHT: u16 = 480;"));
        assert!(!source.contains("pub mod display"));
        r.board.touch.as_mut().unwrap().width = Some(0);
        assert!(r.validate().is_err());
    }

    #[test]
    fn swapped_touch_pins_are_emitted_independently() {
        let mut r = resolved();
        let touch = r.board.touch.as_mut().unwrap();
        touch.reset = "PD22".into();
        touch.interrupt = "PD23".into();
        let source = generate::board_source(&r, false).unwrap();
        assert!(source.contains("(hal::chip::gpio::Port::D, 22), (hal::chip::gpio::Port::D, 23)"));
        assert!(!source.contains("gpio::hal::"));
    }
    #[test]
    fn download_uart_is_independent_of_console_routing() {
        let mut r = resolved();
        let source = generate::board_source(&r, false).unwrap();
        assert!(source.contains("uart:self.console,pins:self.pins"));
        r.board.console.peripheral = "uart2".into();
        r.board.console.tx = "PA4".into();
        r.board.console.rx = "PA5".into();
        let source = generate::board_source(&r, false).unwrap();
        assert!(source.contains("uart:self.uart0,pins:self.pins"));
        assert!(source.contains("pub const CONSOLE_UART: usize = 2;"));
    }
    #[test]
    fn generated_pins_and_linker_follow_configuration() {
        let mut r = resolved();
        r.board.display.as_mut().unwrap().backlight = "PE13".into();
        r.board.display.as_mut().unwrap().backlight_active_high = false;
        r.board.touch.as_mut().unwrap().reset = "PD20".into();
        r.memory = Memory {
            stack_size: 8192,
            heap_size: 256,
        };
        let source = generate::board_source(&r, true).unwrap();
        assert!(source.contains("Port::E, 13"));
        assert!(source.contains("Port::D, 20"));
        assert!(!source.contains("Port::D, 23"));
        let linker = generate::linker(&r.memory).unwrap();
        assert!(linker.contains("__stack_top - 8192"));
        assert!(linker.contains(". += 256"));
        assert!(linker.contains("KEEP(*(.weirdo.board))"));
        assert!(linker.contains("ASSERT(__heap_end <= __stack_bottom"));
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    #[test]
    fn flash_partitions_reject_rom_slots_overlap_overflow_and_unaligned_ranges() {
        let valid = FlashLayout {
            application: MemoryRegion {
                offset: 0x40000,
                size: 0x200000,
            },
            filesystem: Some(MemoryRegion {
                offset: 0x240000,
                size: 0xdc0000,
            }),
        };
        valid.validate().unwrap();
        for (offset, size) in [
            (0, 4096),
            (0x20000, 4096),
            (0x40001, 4096),
            (0x40000, 0),
            (0x40000, 1),
            (0xfffff000, 8192),
            (0x40000, 0x201000),
        ] {
            let mut bad = valid.clone();
            bad.application = MemoryRegion { offset, size };
            assert!(bad.validate().is_err());
        }
        let mut r = Resolved {
            board: Board::parse(Q343).unwrap(),
            boot: boot(),
            runtime: runtime(),
            memory: Memory::default(),
            flash: Some(valid),
            linker_script: None,
            fabric: None,
        };
        r.validate().unwrap();
        let digest = r.fingerprint().unwrap();
        r.flash.as_mut().unwrap().filesystem.as_mut().unwrap().size -= 4096;
        assert_ne!(digest, r.fingerprint().unwrap());
        r.board.nor = None;
        assert!(r.validate().is_err());
    }
    #[test]
    fn persistent_images_require_early_recovery() {
        let mut r = Resolved {
            board: Board::parse(Q343).unwrap(),
            boot: "d121-spi-nor".into(),
            runtime: runtime(),
            memory: Memory::default(),
            flash: None,
            linker_script: None,
            fabric: None,
        };
        let mut bytes = r.identity().unwrap();
        assert!(r.verify_identity(&bytes).is_err());
        bytes.extend(RECOVERY_MAGIC);
        r.verify_identity(&bytes).unwrap();
        let source = generate::board_source(&r, true).unwrap();
        assert!(source.contains("fn d121_board_pre_init()"));
        assert!(source.contains("check_button(hal::chip::gpio::Port::A, 0,false)"));
        for custom in [None, Some("/* custom layout */".into())] {
            r.linker_script = custom;
            assert!(
                generate::resolved_linker(&r)
                    .unwrap()
                    .contains("ASSERT(d121_board_pre_init != d121_default_pre_init")
            );
        }
        r.board.boot_button.as_mut().unwrap().pin = "PA12".into();
        assert!(r.validate().is_err());
        r.board.boot_button = None;
        assert!(r.validate().is_err());
        r.boot = boot();
        r.validate().unwrap();
        assert!(
            !generate::resolved_linker(&r)
                .unwrap()
                .contains("ASSERT(d121_board_pre_init != d121_default_pre_init")
        );
        assert!(
            !generate::board_source(&r, true)
                .unwrap()
                .contains("fn d121_board_pre_init()")
        );
    }
    #[test]
    fn ag32_board_is_volatile_and_rejects_inherited_d121_rules() {
        let board = Board::parse(DIRETTA).unwrap();
        board.validate().unwrap();
        assert_eq!(board.chip, "ag32vf303kcu6");
        assert_eq!(board.target(), "riscv32imac-unknown-none-elf");
        assert_eq!(board.psram_bytes(), 0);
        assert!(board.usb.is_none() && board.nor.is_none());
        assert_eq!(board.pins["status_led"].pin, "IO18");
        assert!(board.pins["status_led"].active_high);

        let mut r = Resolved {
            board: board.clone(),
            boot: "ag32-dap-sram".into(),
            runtime: "none".into(),
            memory: Memory::default(),
            flash: None,
            linker_script: None,
            fabric: None,
        };
        r.validate().unwrap();
        let source = generate::board_source(&r, true).unwrap();
        assert!(source.contains("weird_hal::chip::init()"));
        assert!(source.contains("BOARD_IDENTITY"));
        assert!(!source.contains("D121_BOARD_FINGERPRINT"));
        let linker = generate::resolved_linker(&r).unwrap();
        assert!(linker.contains("ENTRY(_start)"));
        assert!(linker.contains("CODE (rx) : ORIGIN = 0x20000000, LENGTH = 0x1000"));
        assert!(linker.contains("HIGH (rw) : ORIGIN = 0x2001a670"));
        assert!(linker.contains("__stack_top = 0x20020000"));
        assert!(linker.contains("KEEP(*(.weirdo.board))"));

        let mut wrong = board.clone();
        wrong.pins.get_mut("status_led").unwrap().pin = "PA0".into();
        assert!(wrong.validate().is_err());
        let mut wrong = board.clone();
        wrong.pins.insert(
            "debug".into(),
            NamedPin {
                pin: "JTMS".into(),
                active_high: true,
            },
        );
        assert!(wrong.validate().is_err());

        r.flash = Some(FlashLayout {
            application: MemoryRegion {
                offset: 0,
                size: 4096,
            },
            filesystem: None,
        });
        assert!(r.validate().is_err());
        r.flash = None;
        r.boot = "d121-rom-sram".into();
        assert!(r.validate().is_err());
        r.boot = "ag32-dap-sram".into();
        r.runtime = "embassy".into();
        assert!(r.validate().is_err());
        r.runtime = "none".into();
        r.memory.heap_size = 16;
        assert!(r.validate().is_err());
    }

    #[test]
    fn override_clocks_regions_and_nor_validation() {
        let project = ProjectFile::parse(
            r#"schema=1
[env.test]
board="guition-jc4827q343"
boot="d121-spi-nor"
[env.test.board_overrides.clocks]
cpu_hz=396000000
[env.test.board_overrides.psram.regions.assets]
offset=1048576
size=1048576
"#,
        )
        .unwrap();
        let resolved = resolve(Path::new("."), &project.select(None).unwrap().1).unwrap();
        let source = generate::board_source(&resolved, true).unwrap();
        assert!(source.contains("CPU_PLAN"));
        assert!(source.contains("pub assets:hal::chip::psram::Region"));
        let mut bad = resolved.clone();
        bad.board.clocks.cpu_hz = Some(399999999);
        assert!(bad.validate().is_err());
        let mut bad = resolved.clone();
        bad.board.psram.regions.insert(
            "overlap".into(),
            MemoryRegion {
                offset: 1048576,
                size: 64,
            },
        );
        assert!(bad.validate().is_err());
        let mut bad = resolved.clone();
        bad.board.psram.regions.insert(
            "outside".into(),
            MemoryRegion {
                offset: 4 * 1024 * 1024,
                size: 64,
            },
        );
        assert!(bad.validate().is_err());
        let mut bad = resolved.clone();
        bad.board.nor = None;
        assert!(bad.validate().is_err());
        let mut bad = resolved.clone();
        bad.board.pins.insert(
            "busy".into(),
            NamedPin {
                pin: "PB2".into(),
                active_high: true,
            },
        );
        assert!(bad.validate().is_err());
        let mut changed = resolved.clone();
        changed.linker_script = Some("custom script".into());
        assert_ne!(
            changed.fingerprint().unwrap(),
            resolved.fingerprint().unwrap()
        );
    }
}
