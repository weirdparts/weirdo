#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let mut usb = board::init().fabric.usb;
    let mut open = false;
    let mut packet = [0; 64];
    loop {
        let connected = usb.is_open();
        if connected && !open {
            usb.write_all(b"Hello from Diretta! Type a message and I'll echo it back.\r\n");
        }
        open = connected;
        let n = usb.read(&mut packet);
        usb.write_all(&packet[..n]);
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
