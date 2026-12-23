//! The design a fabric build reads.

use std::path::{Path, PathBuf};

/// The placement seed is an unsigned 32-bit value on every host.
pub const SEED_RANGE: &str = "--seed must be an integer between 0 and 4294967295";

/// The design and the settings that shape it.
#[derive(Clone, Debug)]
pub struct Project {
    /// Where the design's files are.
    pub root: PathBuf,
    /// AGRV2K package name.
    pub device: String,
    /// Verilog sources.
    pub sources: Vec<PathBuf>,
    /// Top module.
    pub top: Option<String>,
    /// Where the image is written.
    pub output: PathBuf,
    /// Pin constraints.
    pub pcf: Option<PathBuf>,
    /// Build with the AGRV2K uarch (default true).
    pub uarch: bool,
    /// Add the MCU bridge.
    pub mcu_bridge: bool,
    /// Drive the LED pads.
    pub leds: bool,
    /// Target frequency, MHz.
    pub freq: Option<f64>,
    /// Placement seed.
    pub seed: Option<i64>,
    /// Prefer the hard carry chain.
    pub hard_carry: bool,
    /// System clock, MHz (`AGRV2K_SYSCLK`).
    pub sysclk: Option<String>,
    /// External oscillator, MHz (`AGRV2K_HSE`).
    pub hse: Option<String>,
    /// A qualified build profile.
    pub qualified_profile: Option<String>,
    /// An external block is attached.
    pub external: bool,
    /// MCU sources are attached.
    pub mcu: bool,
    /// A flash image is attached.
    pub flash: bool,
}

impl Project {
    /// A project in `root` for `device`, with the defaults a request does not set.
    pub fn new(root: &Path, device: &str) -> Project {
        Project {
            root: root.to_path_buf(),
            device: device.to_string(),
            sources: Vec::new(),
            top: None,
            output: root.join("build.bin"),
            pcf: None,
            uarch: true,
            mcu_bridge: false,
            leds: false,
            freq: None,
            seed: None,
            hard_carry: false,
            sysclk: None,
            hse: None,
            qualified_profile: None,
            external: false,
            mcu: false,
            flash: false,
        }
    }
}
