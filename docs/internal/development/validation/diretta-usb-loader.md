# Diretta USB loader validation, 2026-12-21

The installed loader accepted USB uploads to RAM and flash. The saved
program started on power-up and survived a temporary RAM run. We also
recovered over USB after interrupting each of the two payloads. These
results cover one AG32 board and one macOS host.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta AG32VF303KCU6, `ag32-usb-sram` | Blocking, hardware-tested | Unsupported | Unsupported | Unsupported | Standard Diretta default, `info` and `run` | Reset discards the temporary image |
| Diretta, `ag32-usb` | Blocking, ran from flash | Unsupported | Unsupported | Unsupported | `flash` chooses the USB flash layout | Cold boot and USB retry passed |
| Diretta, `ag32-usb-loader` | Installed over SWD | N/A | N/A | N/A | `weirdo --board diretta bootloader` builds from the bundled SDK | Application erase keeps USB recovery |
| Diretta and custom AG32, SWD | Existing SRAM and flash builds | Unsupported | Unsupported | Unsupported | Default unchanged, USB modes restricted to Diretta | Existing SWD path |
| Other parts | Unchanged | Unchanged | Unchanged | Unchanged | No new upload path | Unchanged |

## Initial tests with a temporary loader

On macOS the Tigard identified device `0x40200001`. For this test only,
the loader ran from high SRAM starting at `0x2001a800`. The test build
disabled flash invalidation and saved-image startup. SWD staged the
loader's `usb0` circuit at `0x20002000`. After configuration the loader
could reuse that space for the application's circuit. We restaged the
loader over SWD before each test. The host detected `Diretta Loader`
and completed `weirdo info` and `weirdo run --no-monitor` over USB-C.

| Program | Program bytes | FPGA bytes | Observation after the loader acknowledged both checksums |
| --- | ---: | ---: | --- |
| IO18 blink | 712 | 99,944 | Runtime signature `41473332` at `20001000`, fabric status `000f0002`, PC `20000152` |
| IO18 blink and USB echo | 4,716 | 99,944 | Same signature and status, PC `20000c24`. The loader disconnected and `Diretta` reappeared. Four repetitions of bytes 0 through 255 echoed exactly. |

This checks execution and USB reattachment. LED frequency was not measured.
The packaged loader build used a separate 20 MHz `usb0` design. The
temporary test does not exercise startup from the loader's flash address.

The bundled SDK built a 7,616-byte loader with entry at `0x80000000`.
ELF inspection put `start_and_wait` at `0x2001b000` and `program_word`
at `0x2001b02a`, both in SRAM. BSS ended at `0x2001ca00`, below the
8 KiB stack at `0x2001e000`. The real fabric compiler produced the
99,944-byte USB circuit with placement seed 2.

## Storage contract

Offsets below are relative to `0x80000000` and ends are exclusive.
The resolver in [ag32.rs](../../../../crates/weird-board-config/src/ag32.rs)
supplies the layout to the linker, the loader and host image checks.

| Start | End | Contents |
| --- | --- | --- |
| `00000` | `04000` | 16 KiB loader |
| `04000` | `1d000` | Loader USB circuit, 25 sectors |
| `1d000` | `26000` | 36 KiB application |
| `26000` | `27000` | One sector for the application record |
| `27000` | `40000` | Application circuit, 25 sectors |

The installed loader keeps data, USB DMA buffers and stack at or above
`0x2001b000`. The SRAM application occupies the low 8 KiB including the
diagnostic mailbox. Its optional 99,944-byte circuit starts at `0x20002000`.

The host sends sequential offsets into the program and then the circuit.
The loader derives physical addresses. A flash update clears the record
before changing either image, checks both CRCs by reading back the images,
then writes the record with its magic word last. Startup must validate the
record and both payloads. There is one application slot and no rollback.
CRC detects corruption. Only use trusted hosts and firmware, since the
protocol does not authenticate updates and applications can access flash.

## Original timed loader and recovery

We used the [USB guide](../../../src/content/docs/hal/diretta-usb.md) with a
Tigard V1.1 on SWD, a Diretta on the Mac's front USB-C port (hub 2-1,
port 2), and BOOT0 low. Weirdo verified the loader and its private circuit
by on-chip CRC. Power cycles switched just that USB port off for two seconds.
The probe remained wired. The reset controller reported `0x0c000000` after
power-up. We observed USB startup before connecting OpenOCD for inspection.

| Test | Observed result |
| --- | --- |
| `weirdo flash` in `ag32-usb` | The board verified a 3,440-byte blink and USB echo program and its 99,944-byte FPGA circuit. The application echoed all 1,024 bytes after handoff. |
| Unattended cold boot | `Diretta Loader` appeared for about four seconds. `Diretta` then appeared and echoed the same 1,024 bytes. The PC was in the application at `0x8001dc68`. |
| `weirdo run --no-monitor` in `ag32-usb-sram` | The 712-byte blink program ran at `0x2000020e` with fabric status `0x000f0002`. The flash record stayed unchanged. After a power cycle the saved USB echo application returned all 1,024 bytes again. |
| Interrupted program | We stopped after the first 1,024 program bytes. After the power cycle the PC remained in the loader at `0x80001798`. |
| Interrupted FPGA circuit | We stopped after all 3,440 program bytes and 5,120 circuit bytes. After the power cycle the PC remained in the loader at `0x80001754`. |

For each interruption the host sent a valid `DUB1` handshake, flash
record and sequential data packets. It closed the port after the last
acknowledgement without sending `FINISH`, then switched power off and
back on. In both cases all six record words at `0x80026000` read
`ffffffff`. After more than five seconds `weirdo info` still found
the loader. A full USB retry verified both images and passed the echo test
without a probe write. This covers interruptions between packets. We did
not cut power during a sector erase, word program or final record write.

The initial OpenOCD reset process was still waiting more than 85 seconds
after starting the verified loader. The board had already handled a USB
upload. We stopped that process and bounded each post-flash reset and
reconnect session to five seconds. No timeout retries a flash write.

We repeated the SWD installation with the updated CLI. The loader program
was byte-identical. The FPGA compiler chose seed 4 on this build. OpenOCD
exited normally. With the saved record cleared, `weirdo info` still found
the loader more than five seconds after a USB power cycle. After restoring
the saved application via USB, the echo passed both immediately and after
another cold boot. The application PC was `0x8001d2fc`, with program CRC
`1bb816f4` and FPGA CRC `59ef94e3` in the committed record.

This initial run did not cover the physical RESET button, a disconnected
probe, other host operating systems or other PCB revisions.
The exact PCB revision was not confirmed during this run.

## Preinstalled loader and application erase

A new `weirdo init usb-default --board diretta` project selected blocking
Rust without a runtime prompt or a `boot` line. Plain `weirdo run` started
the 712-byte blink application with a 99,944-byte circuit on the original
loader. That loader rejected the new erase operation. The saved application's
six record words were unchanged, including CRCs `1bb816f4` and `59ef94e3`.

We then installed the updated 7,732-byte loader on the same board.
The loader binary SHA-256 was
`e4d82e7e94d518615b898d33177882cd32813284db1bebe24585232a82dba74b`.
The seed 4 USB circuit SHA-256 was
`9df5fb4125e1ecfd4f614bdc2f58bd191067dcebdb6026d1dcf34ad14621d941`.

| Command or action | Observation |
| --- | --- |
| `weirdo flash` | Same blink project and configuration. Verified 712 program bytes and 99,944 FPGA bytes. PC `0x8001d20e`. |
| `weirdo erase --yes` | Cleared the record first, erased the application slots and verified all words from `0x8001d000` to the end of flash. |
| Power cycle and `weirdo info` | Loader answered after five seconds. PC `0x800008f6`. All six record words read `ffffffff`. |
| `weirdo run` | Verified both images in RAM. PC `0x2000020e`. Record stayed erased. |
| Restore blink and USB echo via `weirdo flash` | 3,440 program bytes and 99,944 FPGA bytes. Exactly 1,024 bytes echoed before and after a power cycle, with the original application CRCs. |

The `ERASE` request uses operation 5 immediately after a fresh handshake.
An older loader's rejection ends the command. The host never falls back
to an SWD erase. Removing the loader through the Diretta board profile
requires explicit `erase --all --yes` or a direct `ag32-flash` project
and `flash --replace-bootloader`. Custom AG32 defaults remain SWD.

## Direct startup and double-tap recovery

We installed the 8,108-byte first stage on the same board and verified
both images over SWD. The installed loader SHA-256 was
`729f32dab67aeabb4bc6f4b3f1b6fdeff3569b4396b327d1002151e54bc1e7ad`.
The seed 2 USB circuit SHA-256 was
`0200023cc8831d18202a5fb7a1133361afb9a2e586203f492f49ca87ab8843a9`.
The layout and USB protocol are unchanged.

| Test | Observation |
| --- | --- |
| Empty application slot | After a power cycle, `weirdo info` found the loader. `weirdo flash` verified 3,440 program bytes and 99,944 FPGA bytes. The application echoed 1,024 bytes. |
| Cold boot | The new serial device for `Diretta` appeared 0.67 s after the host requested power. The application echoed all 1,024 bytes. The forwarded cause was `0x0c000000` (power and pin). |
| One simulated pin reset | The marker was present at 320 ms and cleared before returning to the application. USB echo passed. |
| Two simulated pin resets | With delays of 160 ms and 295 ms between starts in separate trials, the loader consumed the marker and enumerated as `Diretta Loader`. The saved record was unchanged. |
| Idle and interrupted sessions | `weirdo info` succeeded twice ten seconds apart. After sending only `DUB1` and waiting another ten seconds, it succeeded again. |
| RAM handoff | `weirdo run` loaded a 580-byte program without a circuit. The new HAL read `0x04000000` after the simulated pair and zero after `clear_reset_cause()`. The saved record was unchanged. |
| Software reset with an armed marker | A reset through `RST_CNTL` cleared the marker and returned to the saved echo program. The forwarded cause was `0x10000000`. |
| Interrupted flash | After 3,440 program bytes and 5,120 circuit bytes, we closed the port without `FINISH`. Nine seconds after cycling power, `weirdo info` succeeded and the record still read as six erased words. |
| Restore over USB | The saved program and circuit had their original CRCs (`1bb816f4` and `59ef94e3`). Echo matched all 1,024 bytes both after upload and after a cold boot. The new serial device appeared in 0.63 s. |

The Tigard connection does not drive NRST. To exercise the installed
binary, we halted the echo application, stopped USB DMA, switched to the
internal clock and supplied the pin flag via the tagged reset-cause word
at `0x20001020` with no pending hardware flags. Each simulated tap restarted
execution at `0x80000000`. The first stage itself wrote and cleared the
marker at `0x20001018`. These checks exercise the timer and boot decision.
They do not establish which flags the physical switch sets or whether SRAM
survives an NRST pulse.

For physical acceptance, start with a saved project and the probe
unplugged. Press RESET once and confirm the project restarts. Press twice
within half a second and check for `Diretta Loader` in `weirdo ports`
after ten seconds. Check before running `weirdo info`, since it can trigger
a separate automatic reset. Press once to exit and verify the saved
project still runs. Repeat with a saved program that stalls before
initializing USB.

## USB serial reset at 1200 baud

The first test build entered recovery from a RAM program when there was
no saved project. With a valid flash record it restarted the saved app.
After a real software reset, two sentinels in the low diagnostic mailbox
(`0x20001024` and `0x2000103c`) had become zero. A third at `0x20010000`
survived. Restarting the PC in the earlier double-tap test skipped that
part of startup.

The revised USB layouts reserve the top 16 bytes of SRAM and set
`__stack_top` to `0x2001fff0`. The loader and applications use the first
two words for a request and its complement. Software resets and pin
resets use distinct values. The loader consumes the request before
checking the saved project. The diagnostic mailbox still passes the
reset cause to the application within a single boot. SWD layouts keep
`__stack_top` at `0x20020000`.

The installed 8,508-byte loader SHA-256 was
`65c10e457d75e983d473b7090ded5c32dbebcf9f1814528f52538a6fd6299380`.
Its seed 4 USB circuit SHA-256 was
`9df5fb4125e1ecfd4f614bdc2f58bd191067dcebdb6026d1dcf34ad14621d941`.

| Test on the same macOS host | Observation |
| --- | --- |
| Fresh application | A project generated with `weirdo init` and the USB echo loop built for both USB layouts. The on-board loader verified 3,744 program bytes and 99,944 circuit bytes in flash. The program appeared as `Diretta App`. |
| Serial use | Dropping DTR at 115200, holding an open port at 1200, and switching from 1200 to 9600 before dropping DTR all preserved the same port. The application echoed data in each case. |
| `weirdo --port /dev/cu.usbmodem21201 info` | With a valid saved project, the CLI requested 1200 baud, reconnected to `Diretta Loader` and completed the handshake in 0.56 s. The request words were cleared. A test word at `0x2001fff8` survived. The saved record was intact. |
| Two successive `weirdo run` commands | The first started from a cold-booted flash application and the second from the RAM application. Both requested the loader automatically and verified 4,752 program bytes and 99,944 circuit bytes in RAM. The application echoed 1,024 bytes each time. The flash CRCs stayed `ecc687ab` and `59ef94e3`. |
| `weirdo flash` from the running saved app | Weirdo requested the loader, completed the handshake and verified the program and circuit. The application echoed all 1,024 bytes immediately and again after a power cycle. |
| Loader and ordinary software reset | Opening the loader itself at 1200 and dropping DTR left the serial device unchanged. A subsequent software reset via `RST_CNTL` with no marker started the saved app. OpenOCD reported register flush errors on reset. A fresh connection confirmed the application PC and forwarded software flag, and 1,024 bytes echoed correctly. |
| Earlier SDK | A 4,716-byte RAM application appeared as `Diretta` and still echoed data. The CLI prompted for a double tap without sending a reset. With the same simulated pin flags as above, the timer armed `0x2001fff0` and the second tap consumed it. The waiting CLI completed its handshake. |

The automatic path requires the blocking Rust USB application to poll
`usb0`. The loader, direct SWD layouts and custom AG32 boards omit the
hook. Rust with Embassy, Arduino and MicroPython remain unsupported on
Diretta. Unit tests cover ambiguous ports, mismatched USB identities
and reset flags. Multiple physical boards and other host operating
systems remain untested.

## Physical RESET on the 1200-baud loader

The operator pressed the board's RESET switch with the Tigard still
wired. We monitored USB device identities on macOS without opening the
serial port. This let us distinguish button entry from an automatic
1200-baud request.

| Action | Observation |
| --- | --- |
| One press with the saved blink-and-echo application running | `Diretta App` disconnected and returned with a new USB device ID. |
| Two quick presses | `Diretta Loader` appeared and stayed present for more than ten seconds before we opened the port. `weirdo info` then completed the loader handshake. |
| One press in the loader | `Diretta App` returned and echoed all 1,024 test bytes. |

### A stalled application with no FPGA circuit

We flashed a 432-byte application that immediately loops in `main`
without calling `board::init()`. The program counter read `0x8001d100`,
the branch back to the start of that loop. macOS still listed the old
loader port after handoff. A port name alone is insufficient evidence
of recovery.

The 8,508-byte loader unexpectedly opened on a single press and again
on cold boot. The saved program had CRC `f1bb3dc5`. The stored fabric
length and CRC were both zero. After checking the empty image, CRC0's
data register still held `0e44c23a`, the uncomplemented program result.
The loader rejected the valid record. Those resets do not establish
double-tap recovery from a stalled application.

The HAL now returns zero for the CRC-32 of an empty slice without
reading CRC0. The revised 8,516-byte loader SHA-256 is
`829fa2a4edef5a306d4b7a7657e55fd32fbfbe85ec111cefa2e568fb85ba0602`.
Its seed 2 USB circuit SHA-256 is
`0200023cc8831d18202a5fb7a1133361afb9a2e586203f492f49ca87ab8843a9`.

With the corrected loader we flashed the same 432-byte image. After
cycling power the program counter was `0x8001d100` and the forwarded
flags were `0x0c000000`. The program stayed in its loop. We verified
the handoff by reading the PC because macOS still listed the old port.

We simulated two pin resets through SWD on this build. The first armed
the marker at `0x2001fff0`, the second cleared it and `weirdo info`
completed the handshake. The physical retest below used the same
corrected loader.

We also interrupted two flash uploads on the corrected loader. The
first ended after 1,024 program bytes and the second after all 3,744
program bytes and 5,120 FPGA bytes. After each power cycle all six
record words were erased, the PC was in the loader and the USB
handshake succeeded.

We restored blink and USB echo with `weirdo flash`. The original CRCs
`ecc687ab` and `59ef94e3` matched. The app echoed 1,024 bytes immediately
after handoff and again after a power cycle.

### Physical recovery from a cold-booted stall

On the 8,516-byte loader a physical double tap first returned the
running blink-and-echo application to the loader. We then flashed
the 432-byte program without a circuit and cycled power for two
seconds. The forwarded reset cause was `0x0c000000` and the PC was
`0x8001d100`, inside the intentional loop before USB initialization.

The operator double-tapped RESET. macOS registered a new USB device
at the same port. The PC was in the loader at `0x8000158c` and still
in the loader at `0x80001592` ten seconds later. The flash record
still held the stalled program's CRC `f1bb3dc5`. Only then did we
open the port with `weirdo info`, which completed the handshake
without a 1200-baud request. The Tigard remained wired for observation.
No reset was injected through SWD during this test. Recovery with the
probe physically disconnected remains untested.

The recovered loader accepted the original blink-and-echo project
over USB. Both saved CRCs matched. The program echoed all 1,024 bytes
after handoff and again after a cold boot.

## Automatic uploads from the starter project

On the same macOS host and board, we kept the corrected 8,516-byte loader
installed and the Tigard connected. No test below used a probe command or
a RESET press. The initial seven uploads requested the loader at 1200 baud, completed
the USB handshake and verified both payloads. No command needed a port argument.

| Board and boot mode | Blocking Rust | Embassy, Arduino and MicroPython | Weirdo and recovery |
| --- | --- | --- | --- |
| Diretta `ag32-usb-sram` | Hardware passed | Unsupported on AG32 | Generated `usb0` and USB0 interrupt. Repeated `run` accepted with no foreground USB calls. |
| Diretta `ag32-usb` | Hardware passed | Unsupported on AG32 | `flash` from RAM and after cold boot. Automatic return to RAM passed. |
| Diretta with `usb0` removed | Build only in this run | Unsupported on AG32 | USB upload layout retained. Use physical recovery as tested above. |
| Diretta loader | Rebuilt only | Not applicable | Still polls USB. The installed loader was left in place. |
| Direct SWD and custom AG32 | Build checks only | Unsupported on AG32 | No automatic reset hook. Custom template resolution checked without a default USB circuit. |

1. Create a project with `weirdo init app --board diretta`. Leave `src/main.rs`
   unchanged. It calls `board::init()`, discards the handles, then spins.
   Run `weirdo run` twice. Both uploads verified 6,100 program bytes.
   The second upload depends on the interrupt handler in the first program.
2. Append the [2 Hz blink circuit](../../../src/content/docs/boards/diretta.mdx)
   and run again. Keep the USB circuit. Then run the USB echo loop from the
   [HAL guide](../../../src/content/docs/hal/ag32.md#usb-serial) with the
   same blink circuit. The 6,432-byte echo build returned four copies of
   bytes 0 through 255 intact.
3. Restore the unmodified starter source, set blink to 1 Hz and run
   `weirdo flash` twice, reconnecting USB between writes. Both writes
   verified 3,776 program bytes. Set blink to 2 Hz and run `weirdo run`
   again. All circuit payloads were 99,944 bytes. Blink rates here are
   build settings. We did not measure LED frequency.
4. Restore the previous blink-and-echo project. Its program and circuit
   matched the saved binaries byte for byte. The 1,024-byte echo passed.
   Reconnecting the USB 2 side alone caused one immediate read to fail
   with macOS error 6. A retry passed.
5. Run the interrupt-driven echo project in SRAM. All 200 transfers of
   1,024 bytes echoed exactly. Upload the 2 Hz starter to SRAM, send a
   64-byte packet to its unused serial port and upload again. All three
   `run` commands succeeded automatically, including the last one with
   bulk data left unread by the application.

### Cold boot versus USB reconnection

Switching only hub 2-1 port 2 with `uhubctl -e` disconnects USB but does
not reliably remove power. After a RAM run with no echo code, the port
reappeared as `Diretta App` and returned no bytes on two attempts.
Cycling the physical port with both its USB 2 and USB 3 hubs (2-1 and
2-2) restored the saved echo. Only the paired test counts as a cold boot.

We flashed the 1 Hz starter again and ran
`uhubctl -l 2-1 -p 2 -a cycle -d 2` with both hub ports reporting off.
After two seconds for enumeration, `weirdo ports` listed `Diretta App`.
`weirdo info` requested 1200 baud and received
`Diretta USB loader v1, AG32 40200001` without a button press.

We restored the previous blink-and-echo project again. The program and
circuit matched the original binaries. The 1,024-byte echo passed both
immediately and after another paired power cycle.

The starter ELF had 1,932 bytes in `.text` below the diagnostic mailbox
and 1,584 bytes in `.usb_service` at `0x20001040`. The service shares the
upper slot with constants and initial data. The loader's staging addresses
and the reserved 16-byte reset mailbox are unchanged.

| Artifact from this run | SHA-256 |
| --- | --- |
| Final 2 Hz RAM application | `cb5c51a09369af69c981ed0ad80e9b99b92a9a77130ad36fa15d4f86b66c775c` |
| 1 Hz flash application | `fff4f8d9514d32321a5b2240a1393dcaed423f34d5350bd57f5e02c0e3523fd0` |
| Starter USB circuit | `d4b03fbe8964783da3bcf7b1f55543d2e2c6c8e2860c44ecaaf3973aee610a56` |
| 2 Hz blink and USB circuit | `7c6d1544e52f1e86dd577f772c26b5d3f7537ddb0509f7f49cc76da7cac444f7` |
| 1 Hz blink and USB circuit | `108a5daf75897b6a16ce3454f8c94e27c751dc13caecf87bad46adf1fa2770ce` |

Still to check on hardware are Linux reconnects, the new factory loader
build, and operation with the probe physically disconnected.

## USB picker names, 2026-12-22

The application with 1200-baud recovery now reports `Diretta`. The
resident loader reports `Diretta Boot`. Both fit the existing 16-byte
product descriptor. The names in earlier test results describe the
firmware in use at the time. The CLI and WebUSB no longer match the
previous names. Web Serial does not expose product strings to the page.

| Board and mode | Blocking Rust | Other runtimes | CLI and recovery |
| --- | --- | --- | --- |
| Diretta USB flash and SRAM | Hardware passed | Embassy, Arduino and MicroPython unsupported | Automatic 1200-baud entry and 1,024-byte echo passed. |
| Diretta USB loader | Installed via Tigard SWD, verified on device | Not applicable | USB handshake and saved program handoff passed. |
| Direct SWD and custom AG32 | Default USB product is `AG32 USB` without the reset hook | Unsupported | Excluded from automatic serial reset. |
| Other boards | Unchanged | Unchanged | Chiare remained connected during automatic selection. |

Before changing the CLI, a temporary RAM program read the original flash
twice over USB. Both 256 KiB reads agreed. The saved record and payload
CRCs matched the previous blink-and-echo run. We ran the new application
in RAM and returned to the original loader at 1200 baud. The installer
then verified the new first stage and the original USB circuit over SWD.

After a paired USB power cycle, the new loader completed the handshake.
It verified the rebuilt echo application and the original 99,944-byte
application circuit in flash. The board echoed four repetitions of bytes
0 through 255 after handoff and after a cold boot. With both boards
connected on macOS, the rebuilt CLI selected Diretta at 1200 baud and
`weirdo --board diretta info` reported AG32 `40200001`. Cycling both
sides of hub 2 port 2 restored the saved echo application.

| Installed image | SHA-256 |
| --- | --- |
| 8,676-byte loader | `9aedd67ba670de4ecb0d795f356a867dd6109cad3eff6ed211d28301d17677b0` |
| Loader circuit | `0200023cc8831d18202a5fb7a1133361afb9a2e586203f492f49ca87ab8843a9` |
| 4,136-byte application | `b266a55fc75b01d35088018bd5efdd4f2c47768c3379108fa82f4efe5f7c0627` |
| Blink and USB circuit | `611d61b20a05bccac5d17ab6b013ec6b0c82345e0eff3bdd45276a92785e2526` |
