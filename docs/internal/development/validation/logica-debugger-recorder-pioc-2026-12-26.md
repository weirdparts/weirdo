# Logica: debugger, pin recorder and PIOC, 2026-12-26

One Logica (CH32X035G8U6) on macOS over its own USB cable, with nothing connected to its
pins and without a probe. The requests came from the IDE's own code (`app/src/debug`,
`app/src/capture`, `app/src/pioc`) and its WebAssembly modules, run in Node on the board's
serial port.

## Debugger

| Runtime | Built by | Result |
| --- | --- | --- |
| Arduino | CLI, `flash --debug` | Breakpoints, step over, into and out, recursion, run to a line, pause, edit a value, faults |
| Arduino, interrupt handler | CLI | Stops in an `attachInterrupt` function, steps into what it calls, and goes on. The loop then steps past interrupts |
| Embassy | CLI | Breakpoints, steps over `.await` and out of an `async fn`, panics |

- `ebreak` and the triggers use vector 9, not the exceptions' vector 3. The first build only
  had vector 3, so the first stop was a crash and a reset. Both now go to the debugger.
- A step with the stack and all variables took 11 to 40 ms, a pause 58 ms.
- Faults are exact: the pc is at the load or store, and `mtval` has the address.

| Access | Result |
| --- | --- |
| Load at `0x20005000`, `0x0000f800`, `0x08010000`, `0x1fff8000` | Cause 5 |
| Store at `0x20005000` | Cause 7 |
| Load at `0x20000001` | Cause 4 |
| Load at `0x40028000`, `0x50000000`, `0x60000000`, `0xc0000000` | No fault, meaningless value |
| Store at `0x30000000`, `0xfffffff0`, `0x00000100`, `0x08000100` | No fault, nothing changes |
| Call to `0x30000000` or `0x20000000` | Cause 2 |

- With a 1 second watchdog, the program stayed stopped for 3.5 seconds and then went on.
- The 1200 baud reset worked from every kind of stop and fault.
- A panic shows its line. The functions of a panic don't save who called them, so the variables
  are missing there. The message is too, because passing it on added 7 KB to every Rust
  program, with or without the debugger.

## Pin recorder

A sketch with 1 kHz PWM on PA6, a pin that toggles in the loop, one that changes every
5 ms and a short pulse every millisecond.

- One port at 2 million samples a second, 4,000 samples: 251 us high and 749 us low on PA6
  in every period.
- Three ports at 68,182 samples a second: the 5 ms halves of PB12 were 4,987 and 5,031 us, which
  is the loop's own delay.
- Triggers on a rise and a fall, on one port and with three, were at the sample that changed.
- PC18 and PC19 of a running PIOC program with 100 us halves, 1,744 samples.
- The longest gap between two rounds of the loop was 93 us without the recorder, 601 us while
  it waited for a pin with 4,000 samples at full speed, and 252 us while the IDE read samples.

## PIOC

The [test sketch](../runtime-probes/ch32-pioc-programs/README.md) plays each device inside the
chip.

| Program | Result |
| --- | --- |
| Square wave | Same as its simulation in all 3,492 samples. A simulation with another period was reported as different |
| Rotary encoder | 12, -8 and 29,992 after steps 2 us apart or more, none missed |
| HX711 | Five values with the right sign, including both ends of the range |
| Serial port | Sent and received 15 bytes each way at 115200 baud at the same time, none lost |
| DHT22 | Humidity and temperature, also below zero. A wrong checksum and a missing sensor give no value |
| 1-Wire | Presence, no presence, two bytes written and four read |
| DShot, LED strip | The recording matches the simulation. The motor signal stops by itself |

Commands, queues and variables also worked from the IDE. Loading an edited program into a
running sketch took 2 ms.

Two things that the simulator had wrong, and now does like the chip:

- **The PIOC's pull-ups do nothing.** `SB_PORT_PU0` and `SB_PORT_PU1` keep their value, but the pin stays
  low. WCH's header comments them out for this chip. The driver now turns on the pull-up of
  the pad after the program starts.
- **A rise of IO0 as an input sets `SB_PORT_OUT0`.** IO1 doesn't do this. A program that lets go of
  an open-drain line on IO0 and pulls it low again has to clear the bit each time. The 1-Wire
  driver didn't, so it sent one bit and then drove the line high.

## Not checked

- Real devices: an LED strip, a DS18B20, a DHT22, a load cell or a motor controller.
- Chrome's port picker and the desktop app's window with this board.
- An LQFP48 part, Windows and Linux.
