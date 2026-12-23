#![no_std]
#![no_main]
use core::ptr::{read_volatile,write_volatile};
use weird_hal as hal;
#[allow(dead_code)]
mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
#[hal::entry]
fn main()->! {
    let _chip=hal::chip::init();
    unsafe {
        // SRAM-only diagnostic: load the image while retaining the RC CPU clock.
        let clk=0x0300000c as *mut u32;
        write_volatile(clk,read_volatile(clk)&!(3|(1<<2)|(1<<5)));
        let apb=0x03000060 as *mut u32;write_volatile(apb,read_volatile(apb)|1);
        write_volatile(0x40010000 as *mut u32,1<<6);
        let image=0x20002000 as *const u32;
        for i in 0..24986 {write_volatile(0x4001000c as *mut u32,read_volatile(image.add(i)));}
        write_volatile(0x20001010 as *mut u32,read_volatile(0x40010010 as *const u32));
        write_volatile(0x20001014 as *mut u32,read_volatile(clk));
    }
    loop {core::hint::spin_loop();}
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo)->! {loop {core::hint::spin_loop();}}
