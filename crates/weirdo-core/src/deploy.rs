use clap::Args;
pub mod files;

#[derive(Args)]
pub struct Options {
    /// Use only cached locked packages and local sources; no toolchain required.
    #[arg(long)]
    pub offline: bool,
    /// Leave the friendly REPL open instead of restarting boot.py/main.py.
    #[arg(long)]
    pub no_restart: bool,
    /// Recover an interrupted transaction without installing packages.
    #[arg(long)]
    pub recover: bool,
}
