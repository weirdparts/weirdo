use std::path::PathBuf;

#[derive(clap::Args)]
pub struct Options {
    /// Checked ELF to install; built for the SDK's welcome environment. Default: build it.
    #[arg(long)]
    pub image: Option<PathBuf>,
    /// CSV log; one line is appended per board.
    #[arg(long, default_value = "provision-log.csv")]
    pub log: PathBuf,
    /// Provision boards one after another until `q` + Enter.
    #[arg(long = "loop")]
    pub repeat: bool,
    /// Erase all code flash, including the data partition, before programming.
    #[arg(long)]
    pub erase_first: bool,
    /// Seconds to wait for a board. Default 60; with --loop, wait indefinitely.
    #[arg(long)]
    pub wait: Option<u64>,
    /// Factory project in the SDK's `factory/` directory. Default: the board's id.
    #[arg(long)]
    pub factory: Option<String>,
}
