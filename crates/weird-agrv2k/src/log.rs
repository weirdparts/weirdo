//! nextpnr's `log_info`/`log_warning` as a sink on the context.
//!
//! `log_error` has no equivalent here: a failing function returns an
//! `anyhow::Error` carrying the same text.

use std::fmt::Display;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Events that affect retry decisions. Keep them with their corresponding
/// diagnostics so discarding a speculative route also discards its events.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Event {
    Routed,
    NoFmax,
    Stalled,
    PlacementMiss,
    McuRegions,
    UnreachableBramPin,
}

/// Collected messages, safe to append from several threads.
#[derive(Debug, Default)]
pub struct Log {
    lines: Mutex<Vec<String>>,
    events: Mutex<Vec<(usize, Event)>>,
    partial: Mutex<String>,
    echo: AtomicBool,
}

impl Clone for Log {
    fn clone(&self) -> Self {
        Log {
            lines: Mutex::new(self.lines()),
            events: Mutex::new(self.events.lock().unwrap().clone()),
            partial: Mutex::new(self.partial.lock().unwrap().clone()),
            echo: AtomicBool::new(self.echo.load(Ordering::Relaxed)),
        }
    }
}

impl Log {
    /// `log_info`: stored as `Info: <msg>`, one trailing newline dropped.
    pub fn info(&self, msg: impl Display) {
        self.push("Info: ", msg);
    }

    /// `log_warning`: stored as `Warning: <msg>`.
    pub fn warning(&self, msg: impl Display) {
        self.push("Warning: ", msg);
    }

    fn push(&self, prefix: &str, msg: impl Display) {
        let mut line = format!("{prefix}{msg}");
        if line.ends_with('\n') {
            line.pop();
        }
        if self.echo.load(Ordering::Relaxed) {
            eprintln!("{line}");
        }
        self.lines.lock().unwrap().push(line);
    }

    /// nextpnr's `log`: text as is, stored line by line once each line ends.
    pub fn raw(&self, text: &str) {
        let mut partial = self.partial.lock().unwrap();
        partial.push_str(text);
        while let Some(nl) = partial.find('\n') {
            let line: String = partial.drain(..=nl).collect();
            let line = line.trim_end_matches('\n').to_string();
            if self.echo.load(Ordering::Relaxed) {
                eprintln!("{line}");
            }
            self.lines.lock().unwrap().push(line);
        }
    }

    /// Also print every message to stderr as it arrives.
    pub fn set_echo(&self, echo: bool) {
        self.echo.store(echo, Ordering::Relaxed);
    }

    /// Number of messages so far.
    pub fn len(&self) -> usize {
        self.lines.lock().unwrap().len()
    }

    /// Whether nothing has been logged.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drop every message after the first `len`.
    pub fn truncate(&self, len: usize) {
        self.lines.lock().unwrap().truncate(len);
        self.events.lock().unwrap().retain(|(at, _)| *at < len);
    }

    pub(crate) fn event(&self, event: Event) {
        let at = self.len();
        self.events.lock().unwrap().push((at, event));
    }

    pub(crate) fn events(&self) -> Vec<Event> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|&(_, event)| event)
            .collect()
    }

    /// Every message so far.
    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}
