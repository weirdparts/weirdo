# weird-hal-agm

The AG32 runtime starts applications in SRAM or flash. It initializes
`gp`, `sp`, `.data`, `.bss` and a direct machine trap vector, then calls
the application's `main`.

The `ag32vf303kcu6` feature selects the AGM AG32VF303KCU6. On
[Diretta](../../docs/src/content/docs/boards/diretta.mdx), `weirdo run`
and `weirdo flash` use the preinstalled USB loader. A reset discards
the SRAM program and returns to the saved one. The SWD backend uses
the startup diagnostic that `init()` writes to `0x20001000`.

`fabric` loads the FPGA image a project describes and holds the handles for its
cores: `Registers` for a core's registers on the bus, `registers!` to name them,
drivers for the library cores (`Pwm`, `Gpio`, `Dac`, `Adc`, `Comparator`) and `Interrupt` for the fabric's four
interrupt lines. The UARTs, SPI, I2C, GPTIMER (`timer`), GPIO1 to GPIO3 (`port`) and CAN drivers are the
processor's own peripherals, which reach pins only through the matching core in the
fabric. `Peripherals` holds the ones that need no pins: `watchdog` (WATCHDOG0),
`crc` (CRC0), `rtc`, `iwdg`, `dma` (DMAC0) and `countdown0` to `countdown3`
(the SP804 counters of TIMER0 and TIMER1). `system` reads the reset cause and
boot mode, resets the chip, switches the system clock between the internal
oscillator and the PLL, sets the oscillator, sets the machine timer's prescaler and what freezes under a debugger, and enters sleep or stop. `fcb`
reads and rewrites the fabric RC oscillator's calibration at run time, and
`flash` erases and programs the internal flash and reads its unique ID. `irq` enables the processor
peripherals' own interrupts.
