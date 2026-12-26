# Support matrix

## Boards and chips

| Board | Target | How to start |
| --- | --- | --- |
| [Logica](https://docs.weirdware.net/boards/logica/) | CH32X035G8U6, QFN28 | Use `--board logica` for Arduino, Rust or Embassy. The preset includes D1, BOOT and USB serial. |
| [Diretta](boards/diretta.md) | AG32VF303KCU6, QFN32 | Use `--board diretta` and `weirdo flash` over USB-C. Regular Rust projects can also run temporarily with `weirdo run`. |
| [Aria](https://docs.weirdware.net/boards/aria/) | CH572D | Experimental chip identification with `weirdo --board aria info` or WebUSB. No firmware builds or uploads. |
| [Custom boards](../src/content/docs/hal/board-files.md) | CH32X035G8U6, CH32X035C8T6, AG32VF303KCU6, D121BAV, D121BBV | Select the exact chip, edit `boards/custom.toml` and check the wiring and recovery path. |

## Runtimes per board

| Target | Rust | Embassy | Arduino | MicroPython |
| --- | --- | --- | --- | --- |
| Logica and custom CH32X035 | Yes | Yes | Yes, package limits apply | No |
| Diretta | Yes | Yes | Digital I/O and interrupts, UART, I2C, SPI, PWM, ADC, CAN, USB Serial | The same, with a USB REPL |
| Custom AG32 | Yes | No | No | No |
| Aria | No | No | No | No |
| Custom D121 | Yes | Yes | Yes | Yes |

The IDE can [debug](https://docs.weirdware.net/ide/debug/) Rust, Embassy and Arduino on
Logica and Diretta. Other boards and MicroPython have no debugger.

The IDE can [record pins](https://docs.weirdware.net/ide/build/#record-pins-on-logica) of
Rust, Embassy and Arduino programs on CH32X035 boards with a USB console. On Diretta it
records [signals in the FPGA](https://docs.weirdware.net/ide/build/#capture-signals-on-the-board).

These entries describe the project types Weirdo can generate. A successful
build does not verify the supply, pinout or recovery circuit on a specific PCB.
All runtimes are experimental. See [choosing a runtime](runtimes.md).

See the [Diretta runtime tests](../internal/development/validation/diretta-runtimes.md)
for the tested USB images, recovery checks and peripheral limits.

## AG32 capabilities

| Capability | Status |
| --- | --- |
| [Diretta USB loader](https://docs.weirdware.net/hal/diretta-usb/) | Experimental. [Hardware-tested on macOS](../internal/development/validation/diretta-usb-loader.md) with SWD installation, USB uploads to SRAM and flash, [automatic reset from a starter project](../internal/development/validation/diretta-usb-loader.md#automatic-uploads-from-the-starter-project), cold boot and recovery after interrupted program and FPGA uploads. One saved application, no rollback. |
| CMSIS-DAP target identification | Hardware-tested: device ID `0x40200001` |
| RV32IMAFC SRAM execution | Hardware-tested with a C signature and a Weirdo-generated Rust image |
| AG32 SWD `weirdo build` / `run --no-monitor` | Hardware-tested: device ID `0x40200001`, `misa=0x40801125`, SRAM PC `0x200000f4` |
| Fabric cores from `weird.toml` | Hardware-tested: `blink`, `pwm`, `uart0` and a project Verilog module with registers, built by `weirdo build` and used through `board::init().fabric`. Every header I/O pin measured as a plain input and as a plain output. With strict routing, 0 of 80 placements of two test designs gave a wrong output |
| Open-drain and bidirectional pins, pad pull-ups | Hardware-tested on 17 of 19 pins |
| `gpio`, `gpio1` to `gpio3`, `extint`, `uart1` to `uart4`, `spi0`, `spi1`, `i2c0`, `i2c1`, `gptimer0` to `gptimer4`, `can0` cores and fabric interrupts | Hardware-tested: GPIO both ways, the change interrupt, processor GPIO2 outputs, inputs and edge interrupts, external interrupt lines interrupting and waking the chip from stop, UART1 to UART4 sending and receiving, SPI0 and SPI1 together with read-back, I2C0 and I2C1 together addressing with no device present, timer PWM on all five timers and capture on lanes of each processor-edge tile, CAN frames in self-test mode, and acknowledgement, reception and arbitration against a second node emulated in the fabric (no transceiver) |
| `usb0` core: USB serial (CDC ACM) | Hardware-tested on macOS from SRAM and from flash: enumeration and a 200,000-byte echo. New Diretta projects service USB in the background at a default system clock of 20 MHz. Reattachment depends on the host port. Direct USB worked after six power cycles and five software resets |
| UART flow control | Hardware-tested: RTS under software and receive-FIFO control, and CTS holding transmission, on UART0 to UART4 |
| `dac0`, `dac1`, `adc0` to `adc2`, `cmp0` cores | Hardware-tested: each ADC reading a DAC within a few counts of full scale; ADC0 reading DAC1 through a header pin across the range, matching the logic analyzer's voltage readings; ADC inputs on header pins at 0 V and 3.3 V; comparator units 1 and 2 against the internal reference, one unit per design, with hysteresis working and the mode bit narrowing it. Not calibrated against a meter. All five analog cores built together on the third placement seed and worked |
| Processor peripheral interrupts (`irq`) and DMA (`board.chip.dma`) | Hardware-tested: GPTIMER0 interrupting at 1 kHz (998 a second by the host's clock), UART0 receive interrupts taking 120 of 120 bytes, a 1000-word DMA copy, 1950 bytes sent through UART0 by DMA intact, and the DMA done interrupt. Other sources and DMA requests are untested |
| Independent watchdog (`board.chip.iwdg`) | Hardware-tested: fed for 3 s, then reset 1.2 s and 4.6 s after the last feed for 1 s and 4.6 s timeouts; the reset flag reads back |
| UART console, `weirdo run` and `monitor` | Hardware-tested at 115200 on U0_TX and U0_RX through a `uart0` core |
| Direct SWD flash and full erase | Hardware-tested on a board with the BOOT0 rework: program and fabric written over SWD, checked by on-chip CRC, started from flash; erase and re-flash as the recovery path. Option bytes are not written |
| Dump | Unavailable: bulk reads of programmed flash over SWD are not reliable |
| Embassy, Arduino, MicroPython | Experimental on Diretta with USB flash boot. See the [runtime checks](../internal/development/validation/diretta-runtimes.md). |

On the v0 layout BOOT0 floats, so an unmodified board sits in the UART ROM loader
and does not start a flashed program at power-up.

## D121 capabilities

On custom D121 designs, the table assumes the matching components and
configuration. Hardware results cover one D121BAV setup. D121BBV has
build coverage only.

| Capability | Rust / Embassy | Arduino | MicroPython |
| --- | --- | --- | --- |
| Display and multitouch | Owned devices; embedded-graphics integration | Explicit device objects | Explicit device objects; upstream `framebuf` and RGB565 tile copies |
| Console and timing | Blocking and async UART, Embassy time | `Serial`, `Print`, `Stream` and timing | Friendly and raw REPL, Ctrl-C, soft reset and `time` |
| GPIO, UART and I2C | Shared HAL drivers | GPIO, UART and `Wire` | `Pin`, `UART` and `I2C` |
| Hardware SPI | Shared driver; electrical qualification incomplete | Adapter implemented; electrical qualification incomplete | Adapter implemented; electrical qualification incomplete |
| ADC and PWM | Shared drivers; electrical qualification incomplete | Conversions and PWM configuration tested on D121BAV; accuracy and waveforms unqualified | Conversions and PWM configuration tested on D121BAV; accuracy and waveforms unqualified |
| GPIO interrupts | Shared interrupt routing | ISR callbacks tested with the onboard touch controller | Deferred edge callbacks tested with the onboard touch controller |
| Persistent storage | Partition-aware NOR primitives | File/FS over LittleFS. A D121BAV RAM probe and interchange with MicroPython after reset passed | LittleFS, saved imports and startup files |
| Timers | HAL timer and Embassy time | `millis` and `delay` | Virtual `machine.Timer` callbacks. One-shot, periodic, GC and VM-reset cancellation tested in RAM and persistent firmware on D121BAV |
| Watchdog and reset | Owned D121 driver; feed, expiry and reset tested through the foreign bindings | Feeding, expiry and direct reset returned to installed firmware on D121BAV | `WDT` feed and expiry, persistence across VM reset and `machine.reset` tested on D121BAV; saved files preserved |
| Application files | Not applicable | File/FS in sketches; no Arduino serial file-transfer protocol | `weirdo fs` for application and data files and `main.py` |
| Package dependencies | Cargo | Locked project libraries through weirdo | Locked source and portable `.mpy` deployment without rebuilding firmware |

GPIO, console UART, timing, PSRAM, RGB display, I2C1 touch and NOR have been
exercised on D121BAV/BAV. The onboard I2C tests ran scans, address probes, held
transactions and repeated-start reads at 100 and 400 kHz against the touch
controller. They do not qualify another bus route or an attached external
device. SPI1 transfers and the QSPI full-duplex interface still need hardware
validation.

Portable format-6 `.mpy` installation, updates, refusal of incompatible
headers, file preservation and cold-start imports passed on D121BAV. Native and
Viper code is unsupported. Package deployment uses a recovery journal and has
passed repeated update and reconnect tests. Recovery after power loss between
completed file operations is tested. Power loss during a flash program or
erase pulse is not. One historical cleanup timeout is still unexplained, so
deployment stays experimental. Keep backups of files you cannot replace.

New peripheral adapters need a firmware rebuild. Updating only the host CLI
cannot add them to an installed VM.

## CH32X035 capabilities

Chip-level results come from separate test setups. They do not qualify
Logica or your custom PCB. Logica has no CC connection to the PD controller.

| Feature | G8U6 (QFN28) | C8T6 (LQFP48) |
| --- | --- | --- |
| USB ISP flash and verify, chip check | Hardware-tested | Hardware-tested; the ROM reports CH32X035C8T6 |
| CDC console echo, reopen, 1200-baud ROM entry | Hardware-tested, Embassy and executor-free | Hardware-tested for Rust, Embassy and Arduino, including from firmware with a running watchdog |
| ROM entry with the executor stalled | Hardware-tested (interrupts enabled) | Not run |
| ADC | Hardware-tested readings, not calibrated against a meter | VDD and VBUS readings (about 3.3 V and 5.3 V), not calibrated against a meter |
| PWM | Hardware-tested from Arduino on PB12 (TIM1 CH4) | No-wiring self-test passed (duty and 1 kHz on several remaps); no scope |
| UART | Hardware-tested from Arduino on USART2 | No-wiring self-test passed on nine routes. The Rust `board::uart_console` is build-only |
| Edge interrupts | Hardware-tested from Arduino | No-wiring self-test passed, including EXTI lines 16 to 23 |
| Internal flash storage | Hardware-tested, persistent across reflash | Hardware-tested, persistent across reflash |
| LittleFS (Arduino) | Host-tested | Hardware-tested |
| Watchdog, software reset, reset cause | Hardware-tested | Hardware-tested |
| Crash reports, crash-loop ROM entry | Hardware-tested | Hardware-tested |
| I2C | Unavailable: I2C1 is bonded only to the USB and SWD pins | Build-only with a real target; without pull-ups it fails at once with a bus error, as designed |
| SPI | `weird_hal::spi` build-only; no Arduino `SPI` | Pin routing and modes passed the no-wiring self-test; data loopback needs a jumper and is untested |
| USB-PD sink | Not applicable | 5 V contracts from a 5 V-only source with both the `usbpd` engine and the compact `pd-sink` (5 V / 1 A, PD rev 3, no hard resets over 2 minutes); higher voltages untested |
| USB HID and MIDI | Build-only | A composite CDC and HID gamepad enumerated on macOS; MIDI build-only |
| Touch keys, op-amps, comparators | Not run | Touch press and release tested on pin 31; op-amps and comparators passed only a no-wiring probe |
| SysTick time, TIM2 PWM, complementary PWM | Not run | No-wiring timer probe passed (Embassy and Arduino), measured from the pads |
| PIOC | Not run | The no-wiring self-test passed |
| Clocks below 48 MHz, sleep, stop, standby, PVD | Build-only | Build-only |
| Option bytes | Read supported, not run; no writes on QFN28 | Read tested; PA21 writes build-only |
| `weirdo run`, `weirdo dump` | Unavailable: USB ISP has no RAM execution or flash readback | Unavailable |
| MicroPython | Unavailable | Unavailable |

See [CH32X035](../src/content/docs/chips/ch32x035.md) for routes and
[hardware test coverage](chips/ch32x035/status.md) for the limits of these results.

## Not supported

- Arduino IDE packaging and native project import or export.
- D121: RTC, USB runtime APIs, shared SPI buses, async I2C, general DMA and
  audio.
- MicroPython: native and Viper `.mpy` code, floating point, `machine.RTC`.
- Hardware debug probes and automatic reset from the CLI on D121 and CH32X035.
  Diretta ships with a USB loader. SWD is available for factory setup and recovery. CH32X035 has no SWD
  backend in Weirdo.
- CH32X035: SPI target mode, I2C DMA, USB-PD source or dual role, USB suspend,
  read and write protection management, an SWD backend in weirdo.

## Records

The
[runtime expansion record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-expansion-2026-10-31.md)
has the final persistent-firmware warm and cold startup tests, the required
BOOT recovery and the exact test limits. The shared watchdog uses the
documented 32000 Hz input. The
[clock correction record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/watchdog-clock-2026-11-01.md)
has its timing, persistent reset, recovery and cold-start checks. The
[runtime parity record](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/validation/runtime-parity-2026-10-31.md)
has the exact images and hardware checks for the runtimes.

The [roadmap](roadmap.md) separates work possible on the current boards
from checks that need measurement equipment or another board.
