use crate::{backends::Link, serial::Connection};
use anyhow::{Result, bail};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    terminal::{disable_raw_mode, enable_raw_mode},
};
use std::{
    fs::OpenOptions,
    io::{self, IsTerminal, Read, Write},
    path::Path,
    time::{Duration, Instant},
};
struct RawMode(bool);
impl Drop for RawMode {
    fn drop(&mut self) {
        if self.0 {
            let _ = disable_raw_mode();
        }
    }
}

pub fn monitor(
    connection: &mut Connection,
    seconds: Option<u64>,
    log: Option<&Path>,
    no_input: bool,
    elf: Option<&Path>,
) -> Result<()> {
    let mut symbols = elf.map(crate::symbols::Symbols::open).transpose()?;
    if let Some(elf) = elf {
        eprintln!(
            "Symbols: {}. This ELF must match the running application.",
            elf.display()
        );
    }
    // Exclusive creation prevents accidentally replacing a prior validation log.
    let mut log = log
        .map(|p| OpenOptions::new().write(true).create_new(true).open(p))
        .transpose()?;
    let interactive = !no_input && io::stdin().is_terminal() && io::stdout().is_terminal();
    eprintln!(
        "Serial terminal. {}",
        if interactive {
            "Ctrl-] exits; Ctrl-C is sent to the device."
        } else {
            "Receive-only; Ctrl-C exits."
        }
    );
    let _raw = if interactive {
        enable_raw_mode()?;
        RawMode(true)
    } else {
        RawMode(false)
    };
    let start = Instant::now();
    let mut buffer = [0; 4096];
    let mut stdout = io::stdout().lock();
    while seconds.is_none_or(|n| start.elapsed() < Duration::from_secs(n)) {
        if interactive
            && event::poll(Duration::ZERO)?
            && let Event::Key(key) = event::read()?
        {
            if key.kind == KeyEventKind::Release {
                continue;
            }
            // Unix terminals encode Ctrl-] as 0x1d. Crossterm reports that
            // byte as Ctrl-5; enhanced keyboard protocols can report Ctrl-].
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char(']' | '5'))
            {
                break;
            }
            let bytes = match key.code {
                KeyCode::Char(c)
                    if key.modifiers.contains(KeyModifiers::CONTROL) && c.is_ascii() =>
                {
                    vec![control_byte(c)]
                }
                KeyCode::Char(c) => c.to_string().into_bytes(),
                KeyCode::Enter => vec![13],
                KeyCode::Backspace => vec![127],
                KeyCode::Tab => vec![9],
                KeyCode::Esc => vec![27],
                KeyCode::Up => b"\x1b[A".to_vec(),
                KeyCode::Down => b"\x1b[B".to_vec(),
                KeyCode::Right => b"\x1b[C".to_vec(),
                KeyCode::Left => b"\x1b[D".to_vec(),
                _ => Vec::new(),
            };
            connection.write_all(&bytes)?;
        }
        connection.port.set_timeout(Duration::from_millis(20))?;
        match connection.port.read(&mut buffer) {
            Ok(0) => bail!("serial port disconnected"),
            Ok(n) => {
                stdout.write_all(&buffer[..n])?;
                stdout.flush()?;
                if let Some(symbols) = &mut symbols {
                    for line in symbols.receive(&buffer[..n]) {
                        // Annotations are never mixed into the raw receive log.
                        eprintln!("\r\n  {line}\r");
                    }
                }
                if let Some(log) = &mut log {
                    log.write_all(&buffer[..n])?;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if let Some(log) = &mut log {
        log.flush()?;
    }
    Ok(())
}

fn control_byte(c: char) -> u8 {
    match c {
        ' ' | '2' => 0,
        '3' => 27,
        '4' => 28,
        '5' => 29,
        '6' => 30,
        '7' => 31,
        '8' | '?' => 127,
        _ => (c as u8) & 0x1f,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_control_characters() {
        assert_eq!(control_byte('c'), 3);
        assert_eq!(control_byte('C'), 3);
        assert_eq!(control_byte('4'), 28);
        assert_eq!(control_byte(']'), 29);
        assert_eq!(control_byte('5'), 29);
        assert_eq!(control_byte(' '), 0);
        assert_eq!(control_byte('?'), 127);
    }
}
