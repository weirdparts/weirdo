# Diretta AG32 bring-up: Raspberry Pi Pico 2 W probe

Date: 2026-11-17

## Hardware identity and connection

- Target board: `chipboards/boards/first-run/diretta` (the checked-in board directory has this spelling).
- Target: blank, never-programmed AGM AG32VF303KCU6, QFN-32 (`KCU6`).
- Probe: Raspberry Pi Pico 2 W, RP2350, attached directly to this Mac by USB.
- The probe is a 3.3 V device. Connect target and probe ground. Do not apply 5 V to any probe GPIO.
- Power Diretta from its own USB-C VBUS input. Its +3V3 pin is regulated output/sense only: do not power or back-drive it from the Pico, Songbird, or a debugger, and do not connect Pico VBUS/VSYS to the target.
- Initial probe USB identity: MicroPython `Board in FS mode`, VID:PID `2e8a:0005`, serial `d9dfd392f458f2e2`, `/dev/cu.usbmodem2131101`.

## Fixed wiring

All connections are direct, one-to-one signal connections. UART directions are relative to the AG32; consequently the AG32 TX lands on the Pico's RX and vice versa.

| AG32 signal | Pico 2 W GPIO | Probe function |
| --- | --- | --- |
| UART0 TX | GP18 | UART RX |
| UART0 RX | GP19 | UART TX |
| JTMS | GP20 | SWDIO / bidirectional debug data |
| JTCK | GP21 | SWCLK / debug clock |
| IO26 | GP17 | Logic-analyzer channel |
| IO27 | GP2 | Logic-analyzer channel |
| IO28 | GP3 | Logic-analyzer channel |
| IO29 | GP4 | Logic-analyzer channel |
| IO31 | GP5 | Logic-analyzer channel |
| NRST | GP11 | Open-drain target reset; never drive high |
| IO7 | GP10 | Logic-analyzer channel |
| IO8 | GP9 | Logic-analyzer channel |
| IO9 | GP8 | Logic-analyzer channel |
| IO10 | GP7 | Logic-analyzer channel |
| IO11 | GP6 | Logic-analyzer channel |

Only JTMS and JTCK are wired for debug. This is the two-wire SWD/DAP connection used by the open AG32 flow, not a four-wire JTAG connection; TDI and TDO are unavailable.

## Probe roles

The Pico 2 W has two firmware roles; they are not simultaneous:

1. **Installed debug/program role:** custom debugprobe firmware, with CMSIS-DAP v2 SWD on GP20/GP21 and open-drain target reset on GP11. Host programming must use AGaMEMnon's AG32-aware OpenOCD; stock OpenOCD can enumerate the probe but cannot perform AG32 target operations.
2. **Available logic-analyzer role:** sigrok-pico RP2350 `dig32` firmware, retained under `reference-downloads/ag32-probe/`. Flash it when captures are needed. Capture channels are GPIO numbers in the table, not automatically the displayed PulseView channel numbers; establish the host channel mapping with a known stimulus.

GP18/GP19 have no hardware-UART function on RP2350A. In debug mode the stock CDC UART is deliberately parked on unconnected GP0/GP1, so **the target UART0 is not bridged by the installed debugprobe image**. UART0 can be observed in analyzer mode; arbitrary-gpio PIO UART bridging remains a possible extension, not available functionality. In analyzer mode do not simultaneously drive the same pins with another probe transport.

Switch roles through BOOTSEL. On this custom debugprobe image, `picotool reboot -f -u` did not transition the Pico; a physical BOOTSEL action is currently required. Disconnect target power before changing wiring; role switching does not make it safe to leave two firmware drivers active.

## Firmware artifacts and reproduction

| Artifact | Source revision | SHA-256 |
| --- | --- | --- |
| `reference-downloads/ag32-probe/debugprobe-ag32.uf2` | debugprobe `262f9625d75a2bad8d76cc228ee5e21ca3a64d3a`; Pico SDK 2.3.1 `079c6f39023649b154152db30f1d781e884879bc`; local `firmware/ag32-probe/include/board_config.h` | `e8107478af7ec91b31ad9337d157004911ef5c5ec2b08440f7ae005dd629f3b3` |
| `reference-downloads/ag32-probe/sigrok-pico2-dig32.uf2` | sigrok-pico `9b7d1442be236d38c87959eb1475ce17a6e2cdd9`, unmodified `pico2_rel3_dig32.uf2` | `75e844bd22acc3cc21aa889e61b3d0015481755008dd0f5ba823941a8ea2e0d7` |

The debug image was built for `PICO_BOARD=pico2` (the wireless hardware is unused) with this exact forced include. `CMAKE_C_FLAGS` must retain the SDK's ARM flags; replacing them with only an include path produces a host-architecture build failure.

```sh
cmake -S reference-downloads/debugprobe \
  -B reference-downloads/debugprobe/build-ag32-custom -G Ninja \
  -DPICO_BOARD=pico2 -DPICO_SDK_PATH="$PWD/reference-downloads/pico-sdk" \
  -DCMAKE_C_FLAGS="-mcpu=cortex-m33 -mthumb -march=armv8-m.main+fp+dsp -mcmse -mfloat-abi=softfp -ftls-model=local-exec -include $PWD/docs/internal/development/firmware/ag32-probe/include/board_config.h"
cmake --build reference-downloads/debugprobe/build-ag32-custom
picotool info -a reference-downloads/debugprobe/build-ag32-custom/debugprobe_on_pico2.uf2
```

The required pin metadata is GP11 reset, GP20 SWDIO, GP21 SWCLK. The flashed image contains that metadata; earlier incorrect images were not flashed.

Flash and verify the selected image:

```sh
picotool load -f -v -x reference-downloads/ag32-probe/debugprobe-ag32.uf2
# After entering BOOTSEL for the analyzer role instead:
picotool load -v -x reference-downloads/ag32-probe/sigrok-pico2-dig32.uf2
```

If `-f` reports that MicroPython is not compatible picoboot code, interrupt its REPL and run `import machine; machine.bootloader()` on its USB serial console, then rerun `picotool load` without `-f`.

## Source references

- Board authority: `../chipboards/boards/first-run/diretta/diretta.kicad_sch` and `diretta.board.json`.
- Open AG32 toolchain: <https://github.com/bbenchoff/AGaMEMnon>, especially `docs/PROGRAMMING.md` and `docs/KNOWN_GOOD_HARDWARE.md`.
- Debugprobe: <https://github.com/raspberrypi/debugprobe>; analyzer: <https://github.com/pico-coder/sigrok-pico>.

## Recovery and safety boundaries

- Keep the AG32 blank until read-only debug and ROM identification are established. This preparation made no target flash writes.
- Only JTMS and JTCK are wired. This is a two-wire ADIv5 debug connection, called C-JTAG by the board source; TDI and TDO are unavailable.
- The first target operation should be read-only identification. A working CMSIS-DAP USB session is not evidence of AG32 communication.
- Board pull-downs R7/R8 hold BOOT0 and BOOT1 low for normal boot. The board documents UART ROM entry as BOOT0 high, BOOT1 low at reset. Neither strap is wired to the Pico, so automated UART-ROM recovery is not yet available; do not pretend that NRST alone enters the ROM.
- Target UART0 is package pin 20 (TX) / 21 (RX), headers J3.3/J3.4. JTMS/JTCK are package pins 24/25, headers J3.5/J3.6. NRST is package pin 4, header J4.2. These positions are from the fabbed layout; the schematic and board spec list a different, older arrangement.
- NRST has a 10 kohm pull-up and 100 nF capacitor on Diretta. Keep the probe released/high-impedance except during reset. Assert only a logic low.

## Bring-up evidence

- 2026-11-17: flashed `debugprobe-ag32.uf2` to RP2350 chip ID `d9dfd392f458f2e2`; picotool readback verification passed and the application rebooted.
- Enumerated as Raspberry Pi `2e8a:000c`, `Diretta AG32 Debugprobe (CMSIS-DAP)`, serial `D9DFD392F458F2E2`; USB serial moved to `/dev/cu.usbmodem2131102` on this host.
- Stock OpenOCD 0.12.0 with `cmsis_dap_backend usb_bulk`, SWD, 100 kHz initialized CMSIS-DAP v2 successfully and reported firmware 2.0.0, SWD support, and interface ready. The macOS HID backend did not find this composite probe; use the bulk backend.
- Later on 2026-11-17: target identity succeeded, a C SRAM signature and the Weirdo Rust SRAM backend ran, and the QFN-32 IO18 blink image loaded with FCB status `0x000f0002`. The user observed D2 blinking. The fabric image disconnects the debug TAP after configuration, so another probe session requires a target power cycle. See `validation/ag32-diretta-2026-11-17.md`.
