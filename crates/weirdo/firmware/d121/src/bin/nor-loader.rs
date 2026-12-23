#![no_std]
#![no_main]
//! Read-only persistent first stage. BOOT recovery runs before this entry.
use core::fmt::Write;
use weird_app_image::{HEADER_LEN, Header, Policy};
use weird_hal::chip;
use weird_nor::Nor;
use weirdo_d121_payloads::{application, board, halt};

#[cfg(not(weird_boot_recovery))]
compile_error!("NOR first stage requires persistent early BOOT recovery");

struct Console(board::Console);
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0.write_blocking(text.as_bytes());
        Ok(())
    }
}

#[weird_hal::entry]
fn main() -> ! {
    let Some(mut p) = board::init() else { halt() };
    let mut log = Console(
        board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .unwrap()
            .unwrap(),
    );
    log.0.write_blocking(b"WEIRDO NOR BOOT V1\r\n");
    let loaded: Result<_, &'static str> = (|| {
        let bus = chip::qspi::Qspi::from_runtime(p.qspi, &mut p.pins).map_err(|_| "QSPI")?;
        let mut flash = Nor::new(bus).map_err(|_| "NOR")?;
        let result: Result<_, &'static str> = (|| {
            let mut raw = [0; HEADER_LEN];
            flash
                .read(board::APPLICATION_OFFSET, &mut raw)
                .map_err(|_| "READ HEADER")?;
            let layout = Header::decode(
                &raw,
                Policy {
                    part: chip::PART,
                    board: board::APPLICATION_FINGERPRINT,
                },
            )
            .map_err(|_| "HEADER")?;
            layout
                .check_storage(board::APPLICATION_CAPACITY)
                .map_err(|_| "PARTITION")?;
            let mut memory = board::psram(p.psram, |_| {})
                .map_err(|_| "PSRAM")?
                .into_region();
            let destination = &mut memory.bytes_mut()[layout.image_range()];
            flash
                .read(
                    board::APPLICATION_OFFSET + HEADER_LEN as u32,
                    &mut destination[..layout.header().file_size as usize],
                )
                .map_err(|_| "READ PAYLOAD")?;
            application::finish(&mut memory, &raw, layout).map_err(|_| "CHECKSUM")?;
            Ok((memory, layout))
        })();
        // Stop QSPI before either ROM recovery or application peripheral reuse.
        let _ = flash.free().free();
        result
    })();
    match loaded {
        Ok((memory, layout)) => {
            log.0.write_blocking(b"NOR VERIFIED; EXEC\r\n");
            log.0.flush_blocking();
            drop(log);
            // SAFETY: readback and all layout checks passed; startup disabled
            // interrupts/DMA/caches, QSPI is stopped and the UART is drained.
            unsafe { application::enter(memory, layout) }
        }
        Err(reason) => {
            let _ = writeln!(log, "NOR FAIL {reason}; ROM RECOVERY\r");
            log.0.flush_blocking();
            drop(log);
            // SAFETY: still in SRAM with its SRAM stack; no DMA/interrupts or
            // cached external memory. QSPI never enables IRQ/DMA and every
            // command is bounded. PSRAM is never used to execute this path.
            let _ = unsafe { chip::boot::enter_download() };
            halt()
        }
    }
}
