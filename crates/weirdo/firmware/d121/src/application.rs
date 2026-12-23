//! Common verified PSRAM handoff for UART and NOR first stages.
use weird_app_image::{BASE, HEADER_LEN, Layout};
use weird_hal::chip;

/// Verify physical readback, initialize BSS/heap/stack and install the handoff
/// record. The caller must have copied exactly the checked payload into PSRAM.
pub fn finish(
    memory: &mut chip::psram::Region,
    raw: &[u8; HEADER_LEN],
    layout: Layout,
) -> Result<(), weird_app_image::Error> {
    // SAFETY: finish stores and force checksum readback from the owned region.
    unsafe {
        core::arch::asm!("fence iorw, iorw", options(nostack));
    }
    let destination = &mut memory.bytes_mut()[layout.image_range()];
    let size = layout.header().file_size as usize;
    layout.verify(&destination[..size])?;
    destination[size..].fill(0);
    memory.bytes_mut()[layout.stack_range()].fill(0);
    memory.bytes_mut()[..HEADER_LEN].copy_from_slice(raw);
    Ok(())
}

/// Abandon the first stage and enter an already verified application.
///
/// # Safety
/// `finish` must have succeeded for this memory/layout without later mutation.
/// Sole-hart SRAM execution, interrupts and DMA stopped, caches disabled, all
/// peripheral operations drained. No PSRAM references may survive the jump.
pub unsafe fn enter(_memory: chip::psram::Region, layout: Layout) -> ! {
    let h = layout.header();
    // SAFETY: caller establishes the handoff contract. Fixed operands prevent
    // changing SP/GP from clobbering a still-needed input register.
    unsafe {
        core::arch::asm!(
            "csrci mstatus, 8", "fence iorw, iorw", "fence.i",
            "mv sp, t1", "mv gp, t2", "li tp, 0", "li ra, 0", "jr t0",
            in("t0") h.entry, in("t1") h.stack_top, in("t2") h.global_pointer,
            in("a0") BASE, options(noreturn)
        );
    }
}
