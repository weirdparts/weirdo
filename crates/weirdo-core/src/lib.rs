//! Shared command grammar for the native and browser frontends.
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

pub mod deploy;
pub mod fabric;
pub mod init;
pub mod libraries;
pub mod pioc;
pub mod provision;

#[derive(Parser)]
#[command(
    name = "weirdo",
    version,
    about = "Build, load, and monitor weird.parts boards"
)]
pub struct Cli {
    #[arg(long = "env", global = true, help = "Named environment in weird.toml")]
    pub environment: Option<String>,
    #[arg(long, global = true, help = "Board profile; overrides weird.toml")]
    pub board: Option<String>,
    #[arg(long, global = true, help = "Serial port; overrides project selection")]
    pub port: Option<String>,
    #[arg(
        long,
        global = true,
        help = "Native USB ISP chip UID; disambiguates multiple WCH devices"
    )]
    pub device: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}
#[derive(Args)]
pub struct MonitorOptions {
    #[arg(
        long,
        help = "Decode labelled panic/trap PCs against this exact application ELF"
    )]
    pub elf: Option<PathBuf>,
    #[arg(long, help = "Stop after this many seconds; default is until Ctrl-]")]
    pub seconds: Option<u64>,
    #[arg(
        long,
        help = "Create a new raw receive log; existing files are refused"
    )]
    pub log: Option<PathBuf>,
    #[arg(long, help = "Receive only, even in an interactive terminal")]
    pub no_input: bool,
}
#[derive(Args)]
pub struct FlashConnection {
    #[arg(long, help = "Reuse a flash loader already running on the board")]
    pub attach: bool,
    #[arg(
        long,
        help = "Start the loader handshake (D121) or request ROM entry through the running application (CH32)"
    )]
    pub initiate: bool,
    #[arg(long, default_value_t=460800, value_parser=clap::value_parser!(u32).range(115200..=921600), help = "UART baud for the D121 flash agent")]
    pub baud: u32,
}
#[derive(Subcommand)]
pub enum Command {
    /// Create an application; choose a board and runtime interactively or with flags.
    Init(init::Options),
    #[command(flatten)]
    Libraries(libraries::Command),
    /// Install locked MicroPython packages through the REPL; no firmware build.
    Deploy(deploy::Options),
    /// Manage MicroPython application/data files without rebuilding firmware.
    Fs(deploy::files::Options),
    /// List, inspect, and validate board configurations.
    Board {
        #[command(subcommand)]
        command: BoardCommand,
    },
    /// Explore the AGRV2K research database in a source checkout (Python 3.11+).
    #[command(hide = true, disable_help_flag = true)]
    Chipdb {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<std::ffi::OsString>,
    },
    /// Assemble or disassemble CH32X035 PIOC programs; no project or hardware.
    Pioc {
        #[command(subcommand)]
        command: PiocCommand,
    },
    /// List serial ports and WCH USB ISP devices without opening them.
    Ports,
    /// Manage the shared tool store in WEIRDO_HOME (default ~/.weirdo).
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// Build firmware for the selected board.
    Build {
        /// Bundled example to build instead of the project; see --list.
        example: Option<String>,
        /// List bundled examples without building or connecting to hardware.
        #[arg(long, conflicts_with = "example")]
        list: bool,
        /// Add the debugger, for stepping through the program in Weirdo IDE. Logica and Diretta only.
        #[arg(long, conflicts_with_all = ["example", "list"])]
        debug: bool,
    },
    /// Show the circuit's pins, the space it uses and its slowest path.
    Circuit {
        /// Print JSON, which also has the circuit's parts and connections.
        #[arg(long)]
        json: bool,
    },
    /// Run the project's testbenches. No board is needed.
    ///
    /// They are in Verilog, VHDL, or Python with cocotb, which needs Python 3.11 or later.
    /// Runs Icarus Verilog 13, which has the GNU General Public License. Its source
    /// is at https://github.com/weirdparts/weirdo/tree/main/toolchains/icarus
    #[allow(rustdoc::bare_urls)]
    Sim {
        /// A testbench such as fabric/edges_tb.v, or the file it tests. Omit to run all.
        testbench: Option<String>,
        /// Record every signal in target/weirdo/sim, as a VCD file.
        #[arg(long)]
        waves: bool,
        /// Show which lines, branches and signal bits the testbenches don't test.
        /// Writes target/weirdo/sim/coverage.info for tools that read LCOV.
        #[arg(long)]
        coverage: bool,
        /// Run them on what the FPGA tools make of the circuit too, and compare
        /// its outputs. Writes the built circuit to target/weirdo/sim as Verilog.
        #[arg(long, conflicts_with_all = ["waves", "coverage"])]
        built: bool,
        /// Print each step and the result as a line of JSON.
        #[arg(long, hide = true, requires = "built")]
        json: bool,
    },
    /// Add a ready-made Verilog block to the project, or list them.
    Block {
        /// A block such as sync. Omit to list all.
        name: Option<String>,
    },
    /// Format the project's Verilog. Lines stay; only the space in them changes.
    Fmt {
        /// Files such as fabric/fifo.sv. Omit to format all in fabric/ and src/.
        files: Vec<String>,
        /// Change nothing, and fail if a file isn't formatted.
        #[arg(long)]
        check: bool,
    },
    /// Prove the assertions in the project's circuits for every possible input.
    Prove {
        /// A file such as fabric/fifo.sv. Omit to prove all.
        file: Option<String>,
        /// Clocks from the start to look for a failure in.
        #[arg(long, default_value_t = fabric::prove::CLOCKS)]
        clocks: usize,
        /// Print each result as a line of JSON, with its signals.
        #[arg(long)]
        json: bool,
    },
    /// Compare a recording from the IDE with a simulation of the circuit.
    #[command(hide = true)]
    Compare {
        /// JSON with the samples.
        recording: PathBuf,
        /// Print each step and the result as a line of JSON, with the signals.
        #[arg(long)]
        json: bool,
    },
    /// Query the device loader, or inspect its flash with `info flash`.
    #[command(args_conflicts_with_subcommands = true)]
    Info {
        #[arg(
            long,
            help = "Start the loader handshake instead of only waiting for it"
        )]
        initiate: bool,
        #[command(subcommand)]
        command: Option<InfoCommand>,
    },
    /// Run firmware in RAM. Diretta uses USB-C and exits after upload.
    Run {
        /// Firmware image. Omit to build the selected project first.
        image: Option<PathBuf>,
        /// Build and run a bundled example; see `weirdo build --list`.
        #[arg(long, conflicts_with = "image")]
        example: Option<String>,
        /// Start the loader handshake instead of only waiting for it.
        #[arg(long)]
        initiate: bool,
        /// Start the image without opening the serial terminal.
        #[arg(long)]
        no_monitor: bool,
        #[command(flatten)]
        monitor: MonitorOptions,
    },
    /// Attach a serial terminal to already-running firmware; no loader commands.
    Monitor {
        #[arg(long, help = "Override the board console baud")]
        baud: Option<u32>,
        #[command(flatten)]
        monitor: MonitorOptions,
    },
    /// Program and verify firmware or a full-device binary dump.
    Flash {
        /// Firmware image. Omit to build the selected project before flashing.
        image: Option<PathBuf>,
        /// Write a full-device dump; requires its companion .toml verification manifest.
        #[arg(long, requires = "image")]
        bin: bool,
        /// Diretta only. Allow a direct SWD image to overwrite the USB loader.
        #[arg(long)]
        replace_bootloader: bool,
        /// Add the debugger, for stepping through the program in Weirdo IDE. Logica and Diretta only.
        #[arg(long, conflicts_with_all = ["image", "bin"])]
        debug: bool,
        /// Never warn again on this computer that a program has no USB.
        #[arg(long)]
        hide_usb_warning: bool,
        #[command(flatten)]
        connection: FlashConnection,
    },
    /// Read CH32X035 option bytes over USB ISP, or change PA21's RST/GPIO function.
    OptionBytes {
        /// PA21 function to set on CH32X035C8T6; without --write only the change is shown.
        #[arg(long, value_parser = ["gpio", "reset"])]
        reset_pin: Option<String>,
        /// RST filter for --reset-pin reset; default keeps the current one, else 128us.
        #[arg(long, value_parser = ["128us", "1ms", "12ms"], requires = "reset_pin")]
        reset_delay: Option<String>,
        /// Write the change once and read it back.
        #[arg(long, requires = "reset_pin")]
        write: bool,
        /// Request ROM entry through the running application's serial port first.
        #[arg(long)]
        initiate: bool,
    },
    /// Build the experimental Diretta USB loader, optionally install it over SWD.
    Bootloader {
        /// Replace existing firmware and invalidate any saved application.
        #[arg(long)]
        install: bool,
    },
    // Factory-only: runnable, but left out of `--help`.
    /// CH32 end-of-line station: check, flash the welcome image, self-test and log each board.
    #[command(hide = true)]
    Provision(provision::Options),
    /// Erase the saved program. Diretta keeps its USB loader by default.
    Erase {
        /// Diretta only. Erase all main flash over SWD, including the USB loader.
        #[arg(long, requires = "yes")]
        all: bool,
        /// Required: confirms that the application and stored data are erased.
        #[arg(long)]
        yes: bool,
        /// Request ROM entry through the running application's serial port first.
        #[arg(long)]
        initiate: bool,
    },
    /// Save all flash to a file and verify it with a second read.
    Dump {
        /// File to write the full-device dump to.
        output: PathBuf,
        #[command(flatten)]
        connection: FlashConnection,
    },
}
#[derive(Subcommand)]
pub enum BoardCommand {
    /// List supported board profiles and capabilities.
    List,
    /// Validate a catalog or local board definition without hardware access.
    Check {
        /// Catalog board id or path to a board definition file.
        board: String,
    },
    /// Print the selected environment's resolved configuration.
    Config,
    /// Export its linker layout; CH32 exports memory.x for the upstream runtime.
    Linker { output: Option<PathBuf> },
}
#[derive(Subcommand)]
pub enum PiocCommand {
    /// Assemble WASM53B source, or compile a `.rs` Rust-subset program, into a
    /// C/C++ header, Rust, a listing or a .BIN.
    Asm {
        source: PathBuf,
        /// Output format.
        #[arg(long, value_enum, default_value_t = pioc::Format::C)]
        format: pioc::Format,
        /// Array name; defaults to the file stem.
        #[arg(long)]
        name: Option<String>,
        /// Write here instead of standard output.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run a program in the simulator. Comments that start with `sim:` say what
    /// the host and the pins do.
    Sim {
        /// Assembly, or a Rust file with a `#[pioc::program]` module or `pioc!`.
        source: PathBuf,
        /// The program to run, if the file has more than one.
        #[arg(long)]
        program: Option<String>,
        /// Write the signals to target/weirdo/sim, or open them in the IDE.
        #[arg(long)]
        waves: bool,
    },
    /// Disassemble a .BIN of little-endian program words.
    Disasm {
        /// Program .BIN file.
        input: PathBuf,
    },
}
#[derive(Subcommand)]
pub enum CacheCommand {
    /// Remove toolchains, packages and downloads no registered project uses.
    Prune,
}
#[derive(Subcommand)]
pub enum InfoCommand {
    /// Query flash identity and capacity without programming it.
    Flash {
        #[arg(long, help = "Change the running agent UART baud after connecting")]
        set_baud: Option<u32>,
        #[command(flatten)]
        connection: FlashConnection,
    },
}

pub mod arduino;
pub mod lock;

#[cfg(any(test, target_arch = "wasm32"))]
mod browser;
#[cfg(target_arch = "wasm32")]
mod wasm;
