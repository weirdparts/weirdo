# Diretta runtime checks, 2026-12-22

One AG32VF303KCU6 Q32 on macOS with the installed Diretta USB loader.
The Tigard stayed attached for register reads. Power tests cycled the board's
USB hub port with the probe wired. This is separate from a fully disconnected
cold start. Chiare shared the USB IDs and remained on a different port.

| Board and boot | Rust | Embassy | Arduino | MicroPython | Weirdo and templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta USB flash, 20 MHz | Original blink and echo restored and tested | Hardware passed, two tasks | Hardware passed, sketch and switch | Hardware passed, frozen main and USB console | Generated projects, bundled SDK, loader verification and hardware readback | 1200 baud from each running app to Diretta Boot, followed by another verified transfer |
| Diretta USB SRAM | Hardware passed, read-only diagnostic | Unsupported | Unsupported | Unsupported | Only regular Rust uses the temporary slot | Reset and power cycle return to the saved app |
| Custom AG32 and SWD | Existing Rust path | Unsupported | Unsupported | Unsupported | Runtime choices require the Diretta definition and USB layout | No change to SWD |
| CH32X035 USB ISP | Unchanged | Unchanged | Shared compiler path, build checks only | Unsupported, flash budget | Separate CH32 target, flags and pin table | No hardware writes in this test |
| D121 SRAM and NOR | Unchanged | Unchanged | Shared adapter, host checks only | Shared VM build, host checks only | Separate PSRAM linker and filesystem | No hardware test in this run |

## Repeating the checks

Create a separate project with `weirdo init NAME --board diretta --runtime RUNTIME`.
Use `weirdo flash` for each saved project. This replaces the current application.
After each verification, wait for the application port to reappear as `Diretta`.
Repeat the application check after a power cycle. Close serial and upload the
next project without touching RESET. The CLI must report a 1200 baud request
and verify the loader before writing.

- **Embassy** ran a 7,620-byte image with a GPIO task and a USB task. Sent
  1,024 bytes, compared the echo, sampled GPIO and repeated the echo after
  cycling USB power. The first IMAC test trapped at `0x8001d8c8` on a
  load-reserved instruction, cause 5, address `0x20002248`. Re-entered the
  loader using its software request over SWD. The working template uses IMC
  with single-hart critical sections. Its disassembly contained no LR, SC or AMO.
  The executor spins and the async USB and GPIO adapters poll at 1 ms.
- **Arduino** ran an 8,892-byte starter, SHA-256
  `c12365da408998b9f64f5034fd59ee33abb201f81e905f024242f1b88f3ee2c2`.
  Observed both D2 states and the same 1,024-byte echo before and after the
  power cycle. Wait for macOS to finish enumerating after cycling power.
  An immediate open of the old device node failed. A fresh open succeeded.
- **MicroPython** packed 99,944 bytes of routed logic into 10,090 bytes.
  The first 36,864-byte slot contains startup code and compressed logic.
  The other 99,944-byte slot holds VM code. The 4 KiB commit sector between
  the two belongs to the loader. Ran the same interactive checks after cycling
  power, including stale-handle rejection, reacquisition by IO name, collection
  of a list of 1,000 integers, integer division by zero, Ctrl-C during sleep,
  Ctrl-D, raw mode and return to the friendly prompt. No writable VFS.
- **Browser assets** used the [lesson digests](../../../src/lessons/sha256.json)
  and the JavaScript/Wasm uploader with a native USB serial bridge. The switch
  sketch changed the GPIO register, the Embassy lesson echoed 1,024 bytes and
  the Python lesson passed the interactive checks. Browser permission UI and
  physical double-tap were not repeated. See the [loader tests](diretta-usb-loader.md)
  for the independent reset path. Unverified here are external GPIO wiring,
  narrow input pulses and recovery during an application stall in each runtime.

## Signal capture

`[fabric.capture]` adds a recorder to the circuit, and the USB driver answers the
IDE's requests for its samples. Not run on a board yet.

| Runtime | State |
| --- | --- |
| Rust, Embassy | Experimental. `with_capture()` is in `board.rs` when the project has the section |
| Arduino | Experimental. Always enabled |
| MicroPython | Experimental on desktop. The browser can't change its circuit |

Checked so far: the recorder in Icarus with the trigger at the start, middle and
end of the buffer, the request parser on the host, and a native build with 18
captured bits at 20 and 60 MHz. The browser test reads a model of the recorder
through Web Serial. Next: flash each runtime, capture a counter with and without
a trigger while the program prints, and compare it with a logic analyzer.

## Capture excerpts

The GPIO snapshots show the level, direction and latch words at the start
of the generated `lights` core. The switch lesson received `1` and then `0`.

```text
Verified images 8540 99944 switch
0x60000000: 00000001 00000001 00000001
0x60000000: 00000000 00000001 00000000
Verified images 7620 99944 embassy
Diretta echo passed: 1024
Verified images 36864 99944 micropython
>>> print(123 * 37)
4551
>>> led.on(); print(led.value())
1
>>> led.off(); print(led.value())
0
>>> led.deinit(); led.on()
ValueError: device is deinitialized
>>> led = Pin("IO18", Pin.OUT); led.on(); print(led.value())
1
>>> import gc; a = [i for i in range(1000)]; gc.collect(); print(a[527]+1)
528
MPY: soft reboot
MicroPython v1.29.0 on 2026-08-24; diretta with AG32VF303KCU6
raw REPL; CTRL-B to exit
```

Read the full flash twice through a temporary SRAM program before testing.
After the larger images, reinstalled the original program with erased padding,
then the original length and circuit to restore the commit record. Two final
reads matched the original 262,144 bytes exactly, SHA-256
`13e99396687626dbcdb6f6839b9d5a962ba18265586fa8c377cff1ee5f2e3bde`.
The original program echoed 1,024 bytes after the final power cycle.
