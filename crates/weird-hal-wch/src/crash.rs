//! Crash records and crash-loop recovery.
//!
//! A CPU exception or a panic (with the `panic-handler` feature) stores a
//! checked record in `.uninit` SRAM and resets the chip. After the next boot,
//! `take_report()` returns it as one line, which `weirdo monitor --elf` decodes.
//! Print it once a terminal is connected and settled: hosts may discard input
//! that arrives while a port is being opened. After [`ROM_AFTER`] consecutive unreported crashes the
//! handler enters the factory ROM bootloader instead of restarting the
//! application, so a crash loop can still be reflashed over USB.
//!
//! A watchdog reset is counted the same way by `boot()`, which generated
//! `board::init()` calls first. A hang with interrupts masked is therefore
//! recoverable once the application has started the watchdog.
//!
//! The handler reads only `mcause`, `mepc` and `mtval`, which are in QingKe V4's
//! implemented CSR list. It cannot catch hangs with interrupts masked, a fault
//! inside this handler, or corruption of its own record and stack.

#![cfg_attr(
    not(all(target_arch = "riscv32", feature = "x035", feature = "usb")),
    allow(dead_code)
)]

/// Consecutive crashes after which the handler enters ROM ISP.
pub const ROM_AFTER: u32 = 3;
const MAGIC: u32 = 0x5743_5241; // "WCRA"

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(C)]
pub(crate) struct Record {
    magic: u32,
    pub(crate) count: u32,
    kind: u32, // 1 trap, 2 panic, 3 watchdog reset
    mcause: u32,
    mepc: u32,
    mtval: u32,
    file: u32,
    file_len: u32,
    line: u32,
    check: u32,
}

impl Record {
    fn checksum(&self) -> u32 {
        [
            self.magic,
            self.count,
            self.kind,
            self.mcause,
            self.mepc,
            self.mtval,
            self.file,
            self.file_len,
            self.line,
        ]
        .iter()
        .fold(0x9e37_79b9, |acc, &v| acc.rotate_left(5) ^ v)
    }
    pub(crate) fn valid(&self) -> bool {
        self.magic == MAGIC && self.check == self.checksum() && matches!(self.kind, 1..=3)
    }
    pub(crate) fn trap(previous: Option<Self>, mcause: u32, mepc: u32, mtval: u32) -> Self {
        Self::sealed(previous, 1, [mcause, mepc, mtval, 0, 0, 0])
    }
    pub(crate) fn watchdog(previous: Option<Self>) -> Self {
        Self::sealed(previous, 3, [0; 6])
    }
    pub(crate) fn panic(previous: Option<Self>, file: &str, line: u32) -> Self {
        Self::sealed(
            previous,
            2,
            [0, 0, 0, file.as_ptr() as u32, file.len() as u32, line],
        )
    }
    fn sealed(previous: Option<Self>, kind: u32, v: [u32; 6]) -> Self {
        let count = previous
            .filter(Self::valid)
            .map_or(1, |r| r.count.saturating_add(1));
        let mut r = Self {
            magic: MAGIC,
            count,
            kind,
            mcause: v[0],
            mepc: v[1],
            mtval: v[2],
            file: v[3],
            file_len: v[4],
            line: v[5],
            check: 0,
        };
        r.check = r.checksum();
        r
    }

    /// One report line, without `core::fmt`. `file` resolves a panic location.
    pub(crate) fn line(
        &self,
        file: impl FnOnce(u32, u32) -> &'static [u8],
        out: &mut [u8; 128],
    ) -> usize {
        let mut n = 0;
        let mut put = |bytes: &[u8]| {
            for &b in bytes {
                if n < out.len() {
                    out[n] = b;
                    n += 1;
                }
            }
        };
        let hex = |v: u32| {
            let mut s = *b"0x00000000";
            for i in 0..8 {
                s[9 - i] = b"0123456789abcdef"[(v >> (i * 4) & 15) as usize];
            }
            s
        };
        let dec = |mut v: u32| {
            let mut s = [b' '; 10];
            let mut i = 10;
            loop {
                i -= 1;
                s[i] = b'0' + (v % 10) as u8;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            (s, i)
        };
        if self.kind == 1 {
            put(b"TRAP mcause=");
            put(&hex(self.mcause));
            put(b" mepc=");
            put(&hex(self.mepc));
            put(b" mtval=");
            put(&hex(self.mtval));
        } else if self.kind == 3 {
            put(b"WATCHDOG reset");
        } else {
            put(b"PANIC at ");
            put(file(self.file, self.file_len));
            put(b":");
            let (s, i) = dec(self.line);
            put(&s[i..]);
        }
        put(b" crashes=");
        let (s, i) = dec(self.count);
        put(&s[i..]);
        put(b"\r\n");
        n
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
mod hardware {
    use super::{ROM_AFTER, Record};
    use core::mem::MaybeUninit;
    use qingke::riscv::register::{mcause, mepc, mtval};

    #[unsafe(link_section = ".uninit.weird_crash")]
    static mut RECORD: MaybeUninit<Record> = MaybeUninit::uninit();

    fn stored() -> Option<Record> {
        // Uninitialized SRAM is only interpreted after its checksum matches.
        let r = unsafe { (&raw const RECORD).cast::<Record>().read_volatile() };
        r.valid().then_some(r)
    }
    fn store(r: Option<Record>) {
        let value = r.map_or(MaybeUninit::zeroed(), MaybeUninit::new);
        unsafe { (&raw mut RECORD).write_volatile(value) };
    }

    /// One-line crash report from a previous boot.
    pub struct Report {
        bytes: [u8; 128],
        len: usize,
    }
    impl Report {
        /// `TRAP mcause=… mepc=… mtval=… crashes=N` or `PANIC at FILE:LINE crashes=N`.
        pub fn as_bytes(&self) -> &[u8] {
            &self.bytes[..self.len]
        }
    }

    /// Take the previous crash, clearing it and the crash-loop count.
    pub fn take_report() -> Option<Report> {
        let r = stored()?;
        store(None);
        let mut bytes = [0; 128];
        let len = r.line(file, &mut bytes);
        Some(Report { bytes, len })
    }

    /// Resolve a panic file name; it lives in this image's flash.
    fn file(ptr: u32, len: u32) -> &'static [u8] {
        let image = 0..crate::flash::CAPACITY;
        if image.contains(&ptr)
            && ptr.checked_add(len).is_some_and(|end| end <= image.end)
            && len <= 96
        {
            unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) }
        } else {
            b"?"
        }
    }

    /// Early-boot check, called by generated `board::init()` before the HAL.
    /// Captures and clears the reset flags (see `watchdog::reset_flags`),
    /// counts a watchdog reset as a crash, and enters ROM ISP after
    /// [`ROM_AFTER`] consecutive unreported crashes.
    pub fn boot() {
        let flags = crate::watchdog::capture_reset_flags();
        if flags.watchdog() {
            let r = Record::watchdog(stored());
            store(Some(r));
            if r.count >= ROM_AFTER {
                crate::usb::enter_rom()
            }
        }
    }

    fn recover(r: Record) -> ! {
        store(Some(r));
        if r.count >= ROM_AFTER {
            crate::usb::enter_rom()
        }
        crate::watchdog::reset()
    }

    #[unsafe(no_mangle)]
    #[allow(non_snake_case)]
    extern "C" fn ExceptionHandler() -> ! {
        recover(Record::trap(
            stored(),
            mcause::read().bits() as u32,
            mepc::read() as u32,
            mtval::read() as u32,
        ))
    }

    /// Record a panic location, then reset or enter ROM.
    pub fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        if let Some(stop) = crate::linked!("__debug_panic", crate::tools::Panicked)
            && let Some(at) = info.location()
        {
            stop(at);
        }
        qingke::riscv::interrupt::disable();
        let (file, line) = info.location().map_or(("?", 0), |l| (l.file(), l.line()));
        recover(Record::panic(stored(), file, line))
    }

    #[cfg(feature = "panic-handler")]
    #[panic_handler]
    fn panic_handler(info: &core::panic::PanicInfo<'_>) -> ! {
        panic(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(r: &Record) -> std::string::String {
        let mut out = [0; 128];
        let n = r.line(|_, _| b"src/main.rs", &mut out);
        std::string::String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn records_count_consecutive_crashes_and_reject_garbage() {
        let first = Record::trap(None, 2, 0x1234, 0xdead_beef);
        assert!(first.valid() && first.count == 1);
        let second = Record::panic(Some(first), "src/main.rs", 42);
        assert_eq!(second.count, 2);
        let mut corrupt = second;
        corrupt.mepc ^= 1;
        assert!(!corrupt.valid());
        assert_eq!(Record::trap(Some(corrupt), 2, 0, 0).count, 1);
        let zero = Record {
            magic: 0,
            count: 0,
            kind: 0,
            mcause: 0,
            mepc: 0,
            mtval: 0,
            file: 0,
            file_len: 0,
            line: 0,
            check: 0,
        };
        assert!(!zero.valid());
    }

    #[test]
    fn report_lines_match_the_monitor_decoder() {
        let trap = Record::trap(None, 2, 0x1a2b, 0);
        assert_eq!(
            text(&trap),
            "TRAP mcause=0x00000002 mepc=0x00001a2b mtval=0x00000000 crashes=1\r\n"
        );
        let panic = Record::panic(Some(trap), "src/main.rs", 1234);
        assert_eq!(text(&panic), "PANIC at src/main.rs:1234 crashes=2\r\n");
        let watchdog = Record::watchdog(Some(panic));
        assert!(watchdog.valid());
        assert_eq!(text(&watchdog), "WATCHDOG reset crashes=3\r\n");
    }
}
