---
title: "AG32 interrupts and DMA"
---

## Interrupts

New Diretta projects reserve `irq::USB0` for [USB serial](/hal/ag32/#usb-serial).
Leave this handler in place and keep other handlers short so your computer
can request an upload while your program runs.

A `gpio` core can interrupt the processor when a watched pin changes.
Its handle comes with a second field, `<name>_irq`.

For a circuit named `pins`, `board.fabric.pins_irq` controls the
interrupt. Start with polling to check the input wiring. This example watches
`p1`, so the circuit must include that input.

```rust
let mut pins = board.fabric.pins;
pins.watch(0b10);
loop {
    if pins.take_changed() & 0b10 != 0 {
        let high = pins.read() & 0b10 != 0;
        // Use the new level here.
    }
}
```

To switch to interrupts, give your handler exclusive access to the GPIO
handle, then call `pins_irq.enable(handler)`. The handler takes no arguments
and must call `take_changed()` or mask the interrupt before returning.
An empty handler will immediately trigger again.

The fabric has four interrupt lines, machine interrupts 16 to 19, assigned to
interrupting cores in name order. Handlers run with interrupts off.

The processor's own peripherals interrupt through `weird_hal::chip::irq`. Tell the
peripheral to interrupt (`Uart::listen`, `Timer::listen`), then enable its source:

```rust
use weird_hal::chip::{irq, timer::Timer0};

fn tick() {
    Timer0::take_update(); // lowers the interrupt
}

timer.listen(true);
// SAFETY: this is the only owner of the GPTIMER0 interrupt source.
unsafe { irq::Interrupt::new(irq::GPTIMER0) }.enable(tick);
```

## DMA

`board.chip.dma` copies memory to memory (`copy`), feeds a UART from memory while
the program carries on (`send`, then `is_busy` or `wait`), and fills a buffer from a
UART's receive FIFO (`receive`, then `end_receive` once the channel is done). SPI
masters move longer frames through it with `Spi::write_dma` and `Spi::read_dma`
(up to 4092 bytes, in 32-bit words, low byte first). Its done interrupt is
`irq::DMAC0_DONE`; take the finished channels with `Dma::take_done`. At the 10 MHz
system clock a copy is slower than a processor loop (9.5 cycles a word against 7).
