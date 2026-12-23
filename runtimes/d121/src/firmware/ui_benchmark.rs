//! One-shot measurements for the internal RAM runner, before user code starts.
use core::fmt::{self, Write};
use weird_hal_ffi::*;

struct Console(u32);
impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut bytes = text.as_bytes();
        while !bytes.is_empty() {
            // SAFETY: this slice remains live for the synchronous ABI call.
            let sent = unsafe { weird_console_write(self.0, bytes.as_ptr(), bytes.len() as u32) };
            if sent.status != WEIRD_OK && sent.status != WEIRD_WOULD_BLOCK {
                return Err(fmt::Error);
            }
            bytes = &bytes[sent.value as usize..];
        }
        Ok(())
    }
}

fn now() -> u64 {
    let time = weird_time_now();
    assert_eq!(time.status, WEIRD_OK);
    time.micros
}

pub(super) fn run() {
    let display = weird_display_open(0);
    assert_eq!(display.status, WEIRD_OK);
    let info = weird_display_info(display.value);
    assert_eq!(info.status, WEIRD_OK);
    let start = now();
    assert_eq!(
        weird_display_fill_rect(display.value, 0, 0, info.width, info.height, 0x001f),
        WEIRD_OK
    );
    let cleared = now();
    assert_eq!(
        weird_display_fill_rect(display.value, 32, 32, 25, 25, 0xffe0),
        WEIRD_OK
    );
    assert_eq!(
        weird_display_fill_rect(display.value, 32, 32, 25, 25, 0x001f),
        WEIRD_OK
    );
    let markers = now();
    assert_eq!(weird_display_present(display.value), WEIRD_OK);
    let presented = now();
    let handle = weird_console_open();
    assert_eq!(handle.status, WEIRD_OK);
    writeln!(
        Console(handle.value),
        "UI BENCH us clear={} marker_pair={} present={}\r",
        cleared - start,
        markers - cleared,
        presented - markers
    )
    .unwrap();
    loop {
        match weird_console_flush(handle.value) {
            WEIRD_OK => break,
            WEIRD_WOULD_BLOCK => (),
            _ => panic!("benchmark console"),
        }
    }
    assert_eq!(weird_close(handle.value), WEIRD_OK);
    assert_eq!(weird_close(display.value), WEIRD_OK);
}
