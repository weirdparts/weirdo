use clap::{Args, ValueEnum};
use std::path::PathBuf;

/// Chips offered for custom boards, in menu order.
pub const CHIPS: [&str; 5] = [
    "d121bav",
    "d121bbv",
    "ch32x035g8u6",
    "ch32x035c8t6",
    "ag32vf303kcu6",
];

#[derive(Args, Debug)]
pub struct Options {
    pub path: PathBuf,
    /// Scaffold a custom board instead of selecting --board.
    #[arg(long, conflicts_with = "board")]
    pub custom: bool,
    /// Chip for a custom board.
    #[arg(long, requires = "custom", conflicts_with = "board", value_parser = CHIPS)]
    pub chip: Option<String>,
    /// Copy a catalog board or local board file into the custom definition.
    #[arg(long, requires = "custom", conflicts_with = "board")]
    pub from: Option<String>,
    /// Application template. Arduino and MicroPython are experimental.
    #[arg(long, value_enum)]
    pub runtime: Option<Runtime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Runtime {
    /// Rust with Embassy, using no_std.
    Embassy,
    /// Rust without an executor, using no_std.
    Rust,
    /// Experimental Arduino C++ application.
    Arduino,
    /// Experimental MicroPython application with a REPL.
    Micropython,
}
impl Runtime {
    pub fn framework(self) -> &'static str {
        match self {
            Self::Embassy | Self::Rust => "rust",
            Self::Arduino => "arduino",
            Self::Micropython => "micropython",
        }
    }
    pub fn foreign(self) -> bool {
        matches!(self, Self::Arduino | Self::Micropython)
    }
    pub fn executor(self) -> &'static str {
        match self {
            Self::Embassy => "embassy",
            Self::Rust | Self::Arduino | Self::Micropython => "none",
        }
    }
}
