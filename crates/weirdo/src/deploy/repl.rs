//! MicroPython's upstream raw REPL and flow-controlled raw-paste protocol.
use crate::backends::Link;
use anyhow::{Context, Result, bail, ensure};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);
const PROMPT: &[u8] = b"raw REPL; CTRL-B to exit\r\n>";
pub struct Repl<L> {
    link: L,
}
impl<L: Link> Repl<L> {
    pub(super) fn fs_exec(&mut self, operation: &str, path: &str, source: &str) -> Result<String> {
        let trace = std::env::var_os("WEIRDO_TRACE_DEPLOY").is_some();
        let start = Instant::now();
        if trace {
            eprintln!("deploy: {operation} {path}");
        }
        let result = self.exec(source);
        if trace {
            eprintln!(
                "deploy: {} ms, {}",
                start.elapsed().as_millis(),
                if result.is_ok() { "ok" } else { "failed" }
            );
        }
        result.with_context(|| format!("{operation} {path}"))
    }
    pub fn connect(link: L) -> Result<Self> {
        Self::connect_mode(link, true)
    }
    #[cfg(test)]
    pub(super) fn connect_live(link: L) -> Result<Self> {
        Self::connect_mode(link, false)
    }
    #[cfg(test)]
    pub(super) fn into_link(self) -> L {
        self.link
    }
    fn connect_mode(link: L, reset: bool) -> Result<Self> {
        let mut repl = Self { link };
        // USB line configuration can complete before the physical UART settles.
        // The Q343 bridge can report a receive error on immediate first TX.
        // Match the proven console checker's settle time, without pulsing reset.
        std::thread::sleep(Duration::from_millis(200));
        // Recover either REPL mode, interrupt the application, then soft-reset in
        // raw mode to release its handles without running boot.py/main.py.
        repl.interrupt_to_prompt()
            .context("interrupting MicroPython into the friendly REPL")?;
        repl.link.write_all(b"\x01")?;
        repl.until(PROMPT, 65536).context("entering raw REPL")?;
        if reset {
            repl.link.write_all(b"\x04")?;
            repl.until(PROMPT, 65536)
                .context("soft-resetting the raw REPL")?;
        }
        Ok(repl)
    }
    fn interrupt_to_prompt(&mut self) -> Result<()> {
        // A just-restarted VM can clear input after the first Ctrl-C arrives.
        // Retry only connection-control bytes, never a Python command or a
        // filesystem mutation. Observe the prompt before entering raw mode.
        let deadline = Instant::now() + TIMEOUT;
        let mut next_interrupt = Instant::now();
        let mut tail = [0; 4];
        let mut received = 0;
        loop {
            let now = Instant::now();
            ensure!(now < deadline, "MicroPython connection prompt timed out");
            if now >= next_interrupt {
                self.link.write_all(b"\r\x03\x03\x02")?;
                next_interrupt = now + Duration::from_millis(500);
            }
            let mut byte = [0];
            let wait = next_interrupt
                .min(deadline)
                .saturating_duration_since(Instant::now());
            if wait.is_zero() {
                continue;
            }
            match self.link.read_exact(&mut byte, wait) {
                Ok(()) => {
                    received += 1;
                    ensure!(
                        received <= 65536,
                        "excess output during MicroPython connection"
                    );
                    tail.rotate_left(1);
                    tail[3] = byte[0];
                    if &tail == b">>> " {
                        return Ok(());
                    }
                }
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) => {}
                Err(error) => return Err(error),
            }
        }
    }
    fn byte(&mut self) -> Result<u8> {
        let mut b = [0];
        self.link.read_exact(&mut b, TIMEOUT)?;
        Ok(b[0])
    }
    fn until(&mut self, end: &[u8], limit: usize) -> Result<Vec<u8>> {
        self.until_timeout(end, limit, TIMEOUT)
    }
    fn until_timeout(&mut self, end: &[u8], limit: usize, timeout: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        while !out.ends_with(end) {
            ensure!(
                out.len() < limit,
                "MicroPython response exceeds {limit} bytes"
            );
            let left = deadline.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "MicroPython response timed out");
            let mut b = [0];
            self.link
                .read_exact(&mut b, left)
                .context("reading MicroPython REPL")?;
            out.push(b[0]);
        }
        out.truncate(out.len() - end.len());
        Ok(out)
    }
    pub fn exec(&mut self, source: &str) -> Result<String> {
        self.exec_timeout(source, TIMEOUT)
    }
    // The ordinary command budget stays at 15 seconds. Development probes can
    // measure deliberately long computations without retrying their execution.
    pub(super) fn exec_timeout(&mut self, source: &str, timeout: Duration) -> Result<String> {
        self.link.write_all(b"\x05A\x01")?;
        let mut header = [0; 2];
        self.link
            .read_exact(&mut header, TIMEOUT)
            .context("waiting for raw-paste negotiation")?;
        match &header {
            b"R\x01" => {
                self.link
                    .read_exact(&mut header, TIMEOUT)
                    .context("reading raw-paste window")?;
                let window = u16::from_le_bytes(header) as usize;
                ensure!(window > 0, "invalid raw-paste window");
                let mut left = window;
                let mut data = source.as_bytes();
                while !data.is_empty() {
                    if left == 0 {
                        match self.byte().with_context(|| {
                            format!(
                                "waiting for raw-paste credit after {} of {} source bytes",
                                source.len() - data.len(),
                                source.len()
                            )
                        })? {
                            1 => left = window,
                            4 => {
                                self.link.write_all(b"\x04")?;
                                bail!(
                                    "MicroPython aborted raw-paste; reconnect to recover deployment"
                                );
                            }
                            b => bail!("unexpected raw-paste flow-control byte {b}"),
                        }
                    }
                    let n = left.min(data.len());
                    self.link.write_all(&data[..n])?;
                    data = &data[n..];
                    left -= n;
                }
                self.link.write_all(b"\x04")?;
                let deadline = Instant::now() + TIMEOUT;
                loop {
                    ensure!(
                        Instant::now() < deadline,
                        "raw-paste acknowledgement timed out"
                    );
                    match self
                        .byte()
                        .context("waiting for raw-paste end acknowledgement")?
                    {
                        1 => (), // Credit can arrive before the end acknowledgement.
                        4 => break,
                        b => bail!("unexpected raw-paste acknowledgement {b}"),
                    }
                }
            }
            b"R\x00" => {
                // Upstream fallback for firmware without raw paste. Small writes
                // avoid overflowing UART receive buffers while the parser waits.
                for chunk in source.as_bytes().chunks(128) {
                    self.link.write_all(chunk)?;
                    std::thread::sleep(Duration::from_millis(20));
                }
                self.link.write_all(b"\x04")?;
                self.link.read_exact(&mut header, TIMEOUT)?;
                ensure!(&header == b"OK", "MicroPython did not accept raw command");
            }
            _ => bail!("unsupported raw REPL response {header:?}"),
        }
        let stdout = self
            .until_timeout(b"\x04", 65536, timeout)
            .context("waiting for command output EOF")?;
        let stderr = self
            .until_timeout(b"\x04", 65536, timeout)
            .context("waiting for command error EOF")?;
        ensure!(self.byte()? == b'>', "missing raw REPL prompt");
        ensure!(
            stderr.is_empty(),
            "MicroPython: {}",
            String::from_utf8_lossy(&stderr)
        );
        Ok(String::from_utf8(stdout)?.replace("\r\n", "\n"))
    }
    pub fn finish(&mut self, restart: bool) -> Result<()> {
        self.link.write_all(b"\x02")?;
        self.until(b">>> ", 65536)?;
        if restart {
            self.link.write_all(b"\x04")?;
            self.until(b"MPY: soft reboot\r\n", 65536)?;
        }
        Ok(())
    }
}
