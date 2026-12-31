//! A warning before saving a program that the computer can't replace by itself.
use crate::{backends::ch32, toolchain::store};
use anyhow::Result;
use std::{fs, path::Path};
use weird_board_config::Resolved;

const HIDDEN: &str = "hide-usb-warning";

/// How to upload again after this program, if the computer can't do it.
pub fn manual_upload(resolved: &Resolved, elf: &[u8]) -> Result<Option<&'static str>> {
    let ch32 = weird_board_config::ch32::is_chip(&resolved.board.chip);
    Ok(resolved.manual_upload(!ch32 || ch32::starts_usb(elf)?))
}

pub fn show(resolved: &Resolved, elf: &[u8], hide: bool) -> Result<()> {
    if let Some(text) = message(manual_upload(resolved, elf)?, hide, &store::home()?)? {
        eprintln!("{text}");
    }
    Ok(())
}

fn message(manual: Option<&str>, hide: bool, home: &Path) -> Result<Option<String>> {
    let file = home.join(HIDDEN);
    if hide {
        fs::write(&file, "")?;
        return Ok(Some(format!(
            "The warning about programs without USB is off. Delete {} to turn it on again.",
            file.display()
        )));
    }
    Ok(manual
        .filter(|_| !file.exists())
        .map(|how| {
            format!(
                "Warning: this program has no USB, so the board leaves the serial port list and weirdo can't restart it for the next upload. To upload again, {how}. Add --hide-usb-warning to stop this warning."
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use weird_board_config::{ProjectFile, resolve_snapshot};

    fn diretta(cores: &str) -> Option<&'static str> {
        let project = format!(
            "schema = 1\n[env.app]\nboard = \"diretta\"\nframework = \"arduino\"\nexperimental = true\nexecutor = \"none\"\nboot = \"ag32-usb\"\n[env.app.fabric]\nclock_mhz = 20\n{cores}"
        );
        let (_, env) = ProjectFile::parse(&project).unwrap().select(None).unwrap();
        resolve_snapshot(&env, weird_board_config::DIRETTA)
            .unwrap()
            .manual_upload(true)
    }

    #[test]
    fn only_programs_without_usb_warn_until_hidden() {
        let home = std::env::temp_dir().join(format!("weirdo-usb-warning-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let usb = diretta("[env.app.fabric.cores.usb]\ncore = \"usb0\"\n");
        let blink =
            diretta("[env.app.fabric.cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n");
        assert_eq!(message(usb, false, &home).unwrap(), None);
        let text = message(blink, false, &home).unwrap().unwrap();
        assert!(text.contains("press RESET twice") && text.contains("SWD programmer"));
        assert!(
            message(blink, true, &home)
                .unwrap()
                .unwrap()
                .contains("is off")
        );
        assert_eq!(message(blink, false, &home).unwrap(), None);
        fs::remove_dir_all(home).unwrap();
    }
}
