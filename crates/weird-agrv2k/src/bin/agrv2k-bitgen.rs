//! Development driver: `agrv2k-bitgen <routed.json> <out.bin> [--data <data dir>] [KEY=VALUE...]`.
//!
//! Options come from the process environment (`AGRV2K_*`), then `KEY=VALUE`
//! arguments. Without `--data`, the parent of `AGRV2K_DATA` (a chipdb directory) is used.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Instant;
use weird_agrv2k::{Options, bitgen};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut positional = Vec::new();
    let mut data = None;
    let mut options = Options::from_process_env();
    while let Some(arg) = args.next() {
        if arg == "--data" {
            data = Some(PathBuf::from(
                args.next().context("--data needs a directory")?,
            ));
        } else if let Some((key, value)) = arg.split_once('=') {
            options.set(key, value);
        } else {
            positional.push(PathBuf::from(arg));
        }
    }
    let [routed, out] = positional.as_slice() else {
        bail!("usage: agrv2k-bitgen <routed.json> <out.bin> [--data <data dir>] [KEY=VALUE...]");
    };
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(
            options
                .env("AGRV2K_DATA")
                .context("pass --data <data dir>")?,
        )
        .parent()
        .context("AGRV2K_DATA has no parent")?
        .to_path_buf(),
    };
    let start = Instant::now();
    let output = bitgen::to_bin(routed, out, &data, &options)?;
    for line in &output.log {
        println!("{line}");
    }
    println!(
        "wrote {} ({} B uncompressed) + {}.comp ({} B compressed) in {:.3} s",
        out.display(),
        output.image.len(),
        out.display(),
        output.compressed.len(),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
