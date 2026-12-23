# weird-hal-wch

weird-hal-wch holds experimental WCH hardware extensions for weird-hal.
Upstream `ch32-hal` owns clock setup, GPIO, peripheral tokens and QingKe
startup. This crate supplies what upstream lacks for CH32X035.

Most projects do not depend on it directly. Enable `ch32x035g8u6,usb` or
`ch32x035c8t6,usb` on `weird-hal`, or create a project with
`weirdo init my-app --board chiare --runtime rust`. For the LQFP48
ch32-pico board, use `--board ch32-pico`.
See the [CH32X035 guide](../../docs/src/content/docs/chips/ch32x035.md).

## What it provides

- The USBFS device controller with a CDC console (`usb-device`,
  `usbd-serial`), and composite USB HID and MIDI (`usb-hid`, `usb-midi`).
- Internal flash program and erase as an `embedded-storage` partition.
- The IWDG watchdog and reset flags, and crash records with crash-loop ROM
  entry (`panic-handler`).
- Drivers that take pins at run time, because upstream's typed drivers need
  pins fixed at compile time. The interrupt-driven features define their
  handlers.
  - ADC1 reads.
  - TIM1/TIM2/TIM3 PWM, and TIM1/TIM2 complementary outputs with dead time.
  - I2C1 and SPI1 masters with `embedded-hal` traits. They are async with
    `embassy`, and SPI supports DMA. `i2c-irq` adds I2C1 target mode.
  - Interrupt-buffered USART1 to USART4 (`uart`).
  - EXTI edge callbacks on lines 0 to 23 (`exti`).
- The op-amps, comparators and touch keys.
- HCLK dividers with sleep, stop, standby and the PVD.
- The PIOC co-processor (`pioc`), with programs written in assembly (`pioc!`)
  or a Rust subset (`#[pioc::program]`).
- USB-PD as a compact interrupt-driven sink (`pd-sink`) or through upstream's
  PHY and the `usbpd` policy engine (`usbpd`).

Select exactly one part feature, `ch32x035g8u6` or `ch32x035c8t6`.

## USB console

The console takes USBFS and PC16/PC17 and uses permanent aligned DMA buffers.
It offers nonblocking and standard async stream methods. Enumeration and
1200-baud ROM entry run in the USB interrupt.

To recover from broken application firmware, use the ROM loader. Hold BOOT at
power-up, or use a blank chip's window after power-up. USB-assisted ROM entry
does not replace independent hardware recovery.

## Status

Controller tests run the real driver against a register fixture and the
upstream CDC stack. They do not qualify electrical behavior, DMA timing or
physical recovery. Enumeration, binary echo, 1200-baud ROM entry and a
following USB update passed on a 5 V custom board with Embassy. The ch32-pico
has run most drivers. See its [board README](../../boards/ch32-pico/README.md).
