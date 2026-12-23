use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Args)]
pub struct Options {
    /// Restart boot.py/main.py after success. Otherwise leave a friendly REPL.
    #[arg(long, global = true)]
    pub restart: bool,
    #[command(subcommand)]
    pub command: Command,
}
#[derive(Subcommand)]
pub enum Command {
    /// List a device directory.
    Ls {
        #[arg(default_value = "/")]
        path: String,
    },
    /// Upload and verify a file, then rename it into place.
    Put {
        local: PathBuf,
        remote: String,
        #[arg(long)]
        force: bool,
    },
    /// Download a device file; refuse an existing destination unless --force.
    Get {
        remote: String,
        local: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Remove one application/data file. Managed package files are refused.
    Rm { remote: String },
    /// Create one directory; parent must already exist.
    Mkdir { remote: String },
}
