#![no_std]
#![no_main]

// SRAM debugger probe only. Leave the chip ID in a0 at the halt loop.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    core::arch::naked_asm!("lui a0, 0x40001", "lbu a0, 0x41(a0)", "2: j 2b",)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop()
    }
}
