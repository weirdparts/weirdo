// Register addresses traced to Luban-Lite commit 77fbe30d, D12x headers.
pub(crate) const CMU: usize = 0x1802_0000;
pub(crate) const GPIO: usize = 0x1870_0000;
pub(crate) const UART: usize = 0x1871_0000;
#[cfg(feature = "rt")]
pub(crate) const CLIC: usize = 0x2080_0000;
#[cfg(feature = "rt")]
pub(crate) const MTIMECMP: usize = 0x2000_4000;
pub(crate) const MTIME: usize = 0x2000_bff8;

pub(crate) fn read(address: usize) -> u32 {
    // SAFETY: callers only pass aligned, documented MMIO addresses for D121.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
pub(crate) fn write(address: usize, value: u32) {
    // SAFETY: private driver code owns the addressed peripheral.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
#[cfg(feature = "rt")]
pub(crate) fn write_byte(address: usize, value: u8) {
    // SAFETY: CLIC registers explicitly allow byte accesses.
    unsafe { core::ptr::write_volatile(address as *mut u8, value) }
}
pub(crate) fn fence() {
    // SAFETY: ordering instruction, no stack or register side effects.
    unsafe {
        core::arch::asm!("fence iorw, iorw", options(nostack));
    }
}

pub(crate) fn enable_clock(offset: usize, module_gate: bool) {
    let address = CMU + offset;
    let gates = (1 << 12) | if module_gate { 1 << 8 } else { 0 };
    write(address, read(address) | gates);
    super::timer::delay_us(30);
    write(address, read(address) | (1 << 13));
    super::timer::delay_us(30);
}

#[cfg(all(
    feature = "rt",
    any(
        feature = "gpio-irq",
        feature = "async",
        feature = "embassy-time-driver"
    )
))]
pub(crate) fn enable_irq(irq: usize) {
    let address = CLIC + 0x1000 + irq * 4;
    write_byte(address + 2, 1); // Level-triggered, vectored, non-nesting.
    write_byte(address + 3, 0xff);
    write_byte(address + 1, 1);
    fence();
}
