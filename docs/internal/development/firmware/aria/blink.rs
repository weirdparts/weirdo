#![no_std]
#![no_main]

// Debugger-only, entered in SRAM with interrupts disabled. No stack, flash,
// clock changes or dependency on a runtime. PA11 is D1 on Aria V1.
// Register offsets follow WCH CH572SFR.h, GPIOA_ModeCfg's 5 mA setting.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    core::arch::naked_asm!(
        "lui t0, 0x40001",
        "li t1, 1 << 11",
        "sw t1, 0xac(t0)", // start low
        "not t2, t1",
        "lw t3, 0xb4(t0)",
        "and t3, t3, t2",
        "sw t3, 0xb4(t0)", // low drive
        "lw t3, 0xa0(t0)",
        "or t3, t3, t1",
        "sw t3, 0xa0(t0)", // output
        "2: sw t1, 0xb8(t0)",
        "li t2, 1000000",
        "3: addi t2, t2, -1",
        "bnez t2, 3b",
        "sw t1, 0xac(t0)",
        "li t2, 1000000",
        "4: addi t2, t2, -1",
        "bnez t2, 4b",
        "j 2b",
    )
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop()
    }
}
