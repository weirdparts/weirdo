//! E907 entry point and non-nesting CLIC interrupt runtime.
//! Normal startup uses the generated SRAM linker. Experimental `rt-psram` needs
//! the checked first stage and its separate application linker contract.

use super::mmio;
use core::sync::atomic::{AtomicBool, Ordering};

// Only SRAM startup establishes this state. Its linker keeps executable code,
// vectors, statics, heap and stack in SRAM; startup drains inherited DMA.
// There is no safe API to move execution or allocate memory in uninitialized
// PSRAM. The PSRAM startup keeps this flag false and adopts a checked reservation.
static SRAM_STARTUP: AtomicBool = AtomicBool::new(false);

pub(crate) fn has_sram_startup() -> bool {
    SRAM_STARTUP.load(Ordering::Acquire)
}

core::arch::global_asm!(include_str!("startup.S"), psram_boot = const cfg!(feature = "rt-psram") as u32);

#[cfg(feature = "rt-psram")]
static PSRAM_FREE_START: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

#[cfg(feature = "rt-psram")]
pub(crate) fn psram_free_start() -> Option<u32> {
    let address = PSRAM_FREE_START.load(Ordering::Acquire);
    (address != 0).then_some(address)
}

#[cfg(feature = "rt-psram")]
fn adopt_startup(handoff: usize) {
    use weird_app_image::{BASE, HEADER_LEN, Header, Policy};
    unsafe extern "C" {
        static __psram_application_contract: u8;
        static D121_BOARD_FINGERPRINT: [u8; 32];
        static __image_start: u8;
        static __application_end: u8;
        static __stack_bottom: u8;
        static __stack_top: u8;
        static __global_pointer: u8;
        fn _start();
    }
    assert_eq!(&raw const __psram_application_contract as u32, 0x5750_4131);
    assert_eq!(handoff, BASE as usize);
    // SAFETY: this entry is only reached from the checked first stage. It
    // initialized PSRAM, reserved its first 64 KiB and copied this full record.
    // No safe application API exposes that reservation or permits retraining.
    let (record, board) = unsafe {
        (
            core::ptr::read(handoff as *const [u8; HEADER_LEN]),
            D121_BOARD_FINGERPRINT,
        )
    };
    let layout = Header::decode(
        &record,
        Policy {
            part: crate::PART,
            board,
        },
    )
    .expect("PSRAM handoff header");
    let h = layout.header();
    assert_eq!(h.load, &raw const __image_start as u32);
    assert_eq!(h.load + h.memory_size, &raw const __application_end as u32);
    assert_eq!(h.entry, _start as *const () as u32);
    assert_eq!(h.stack_bottom, &raw const __stack_bottom as u32);
    assert_eq!(h.stack_top, &raw const __stack_top as u32);
    assert_eq!(h.global_pointer, &raw const __global_pointer as u32);
    let mhcr: u32;
    // SAFETY: read-only E907 cache state. This startup currently requires caches off.
    unsafe {
        core::arch::asm!("csrr {0}, 0x7c1", out(reg) mhcr, options(nostack));
    }
    assert_eq!(mhcr, 0);
    assert_eq!(mmio::read(super::psram::SYSMAP + 0x28), 0x40000);
    assert_eq!(mmio::read(super::psram::SYSMAP + 0x30), 0x60000);
    assert_eq!(mmio::read(super::psram::SYSMAP + 0x34), 4);
    PSRAM_FREE_START.store(layout.free_start(), Ordering::Release);
}

// `riscv/critical-section-single-hart` supplies MIE save/restore. D121 has one
// hart; NMIs must not access data protected by maskable-interrupt exclusion.

/// Last unexpected trap: `mcause`, `mepc`, `mtval`. Inspect with a debugger.
/// Access only while the processor is halted.
#[unsafe(no_mangle)]
pub static mut D121_LAST_TRAP: [u32; 3] = [0; 3];

/// DMA channel enables inherited from ROM, captured before stopping DMA.
/// Inspect only with the processor halted or through a volatile read.
#[unsafe(no_mangle)]
pub static mut D121_BOOT_DMA_CHANNELS: [u32; 4] = [u32::MAX; 4];

#[unsafe(no_mangle)]
extern "C" fn d121_runtime_init(_handoff: usize) {
    #[cfg(feature = "rt-psram")]
    adopt_startup(_handoff);
    // All sources are disabled before changing the controller configuration.
    // CLICINFO on the JC4827Q343 reports 112 slots, including reserved sources.
    let sources = (mmio::read(mmio::CLIC + 4) & 0x1fff) as usize;
    for irq in 0..sources {
        let address = mmio::CLIC + 0x1000 + irq * 4;
        mmio::write_byte(address + 1, 0);
        mmio::write_byte(address, 0);
        mmio::write_byte(address + 2, 1);
        mmio::write_byte(address + 3, 0xff);
    }
    let bits = ((mmio::read(mmio::CLIC + 4) >> 21) & 0xf) as u8;
    mmio::write_byte(mmio::CLIC, bits << 1);
    mmio::write(mmio::CLIC + 8, 0); // No interrupt priority threshold.
    super::timer::set_compare(u64::MAX);
    mmio::fence();
    #[cfg(not(feature = "rt-psram"))]
    SRAM_STARTUP.store(true, Ordering::Release);
}

/// Enable global interrupts after peripheral handlers and the timer are ready.
pub fn enable_interrupts() {
    // SAFETY: the supplied startup has installed the vector table and handler.
    unsafe {
        riscv::interrupt::enable();
    }
}
/// Mask interrupts, returning whether they were previously enabled.
pub fn disable_interrupts() -> bool {
    let enabled = riscv::register::mstatus::read().mie();
    riscv::interrupt::disable();
    enabled
}

#[unsafe(no_mangle)]
extern "C" fn d121_trap(cause: u32, pc: u32, value: u32) {
    if cause & 0x8000_0000 != 0 {
        let irq = (cause & 0xfff) as usize;
        #[cfg(feature = "gpio-irq")]
        if (68..73).contains(&irq) {
            super::gpio_irq::on_interrupt(irq - 68);
            return;
        }
        #[cfg(feature = "embassy-time-driver")]
        if irq == 7 {
            super::time_driver::on_interrupt();
            return;
        }
        #[cfg(feature = "async")]
        if (76..80).contains(&irq) {
            super::uart::on_interrupt(irq - 76);
            return;
        }
        let _ = irq;
    }
    // SAFETY: fatal trap with interrupts disabled, no Rust references are created.
    unsafe {
        core::ptr::write_volatile(&raw mut D121_LAST_TRAP, [cause, pc, value]);
    }
    loop {
        core::hint::spin_loop();
    }
}
