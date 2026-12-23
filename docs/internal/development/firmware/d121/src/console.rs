use crate::board;
use weird_hal::chip;

pub async fn report(uart: &mut board::Console) {
    print(uart, b"IER LCR USR RFL CLIC76 PA1: ").await;
    for address in [
        0x18710004usize,
        0x1871000c,
        0x1871007c,
        0x18710084,
        0x20801130,
        0x18700084,
    ] {
        // SAFETY: read-only diagnostic snapshot of documented registers. No
        // receive data or interrupt-acknowledgement registers are read here.
        let value = unsafe { core::ptr::read_volatile(address as *const u32) };
        let mut text = [b' '; 9];
        for (i, byte) in text[..8].iter_mut().enumerate() {
            *byte = b"0123456789abcdef"[((value >> ((7 - i) * 4)) & 15) as usize];
        }
        print(uart, &text).await;
    }
    print(uart, b"ROM DMA: ").await;
    for i in 0..4 {
        // SAFETY: startup wrote this array before main; nothing mutates it now.
        let enabled = unsafe {
            core::ptr::read_volatile(
                (&raw const chip::runtime::D121_BOOT_DMA_CHANNELS)
                    .cast::<u32>()
                    .add(i),
            )
        };
        uart.write_byte(if enabled == 0 { b'0' } else { b'1' })
            .await;
    }
    print(uart, b"\r\n").await;
}

async fn print(uart: &mut board::Console, text: &[u8]) {
    for &byte in text {
        uart.write_byte(byte).await;
    }
}
