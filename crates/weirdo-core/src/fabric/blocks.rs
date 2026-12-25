//! Ready-made Verilog modules. A project gets each as a file of its own.
use anyhow::{Context, Result};

pub struct Block {
    pub name: &'static str,
    pub text: &'static str,
}

macro_rules! blocks {
    ($($name:literal)*) => {
        &[$(Block { name: $name, text: include_str!(concat!("../blocks/", $name, ".sv")) }),*]
    };
}

pub const BLOCKS: &[Block] = blocks![
    "sync" "handshake" "async_fifo" "pulse_sync" "reset_sync" "debounce" "edge_detect" "tick"
    "fifo" "uart_tx" "uart_rx" "spi_master"
];

impl Block {
    /// The comment at its start, without the slashes.
    fn comment(&self) -> impl Iterator<Item = &'static str> {
        let lines = self.text.lines();
        lines.map_while(|line| Some(line.strip_prefix("//")?.strip_prefix(' ').unwrap_or("")))
    }

    /// What it does, in one sentence.
    pub fn summary(&self) -> String {
        let text = self.comment().collect::<Vec<_>>().join(" ");
        text.split_inclusive(". ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    /// How to use it.
    pub fn example(&self) -> String {
        let lines = self.comment().filter(|line| line.starts_with("  "));
        lines.map(|line| format!("{line}\n")).collect()
    }

    pub fn path(&self) -> String {
        format!("fabric/{}.sv", self.name)
    }
}

pub fn find(name: &str) -> Result<&'static Block> {
    BLOCKS
        .iter()
        .find(|block| block.name == name)
        .with_context(|| {
            format!("there is no block `{name}`; `weirdo block` lists the ones there are")
        })
}

pub fn list() -> String {
    let mut out = String::from("Add one to your project with `weirdo block NAME`.\n\n");
    for block in BLOCKS {
        out += &format!("  {:<12} {}\n", block.name, block.summary());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_says_what_it_does_and_how_to_use_it() {
        for block in BLOCKS {
            let summary = block.summary();
            assert!(
                summary.ends_with('.') && summary.len() < 75,
                "{}: {summary}",
                block.name
            );
            assert!(block.example().contains(block.name), "{}", block.name);
            assert!(block.text.contains(&format!("\nmodule {} ", block.name)));
        }
        let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/blocks"));
        assert_eq!(files.unwrap().count(), BLOCKS.len());
        assert!(find("sink").is_err());
    }
}
