# Registered clock enable on the existing Diretta wiring

The source engine and normal source CLI now build and run a falling-edge-registered
PIN5 enable for the bounded PIN21 clock profile. The subsequent
[2026.12.10 release record](../ag32-release-2026-12-10/README.md) completes
four-host packaging and fresh managed-CLI hardware checks. The preceding R2
release does not support either request.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 500000, enable = "IO5" }
```

The normal project uses the bundled SDK and the ordinary SRAM build/upload
path. The CLI discovers `registered_enable_pin = 5` before accepting this
request. A pin-clock-only engine is refused before probe access. The generated
request uses `pin_clock_enable = 5`; it keeps the processor PLL at 10 MHz.
The engine source API selects the extension with `AGRV2K_PIN_ENABLE5=1` beside
the existing explicit PIN21 options. Only registered mode is admitted.

## Hardware results

The Tigard SRST wire reaches IO5. A normal R2 input-only mirror routed IO5 to
IO14, observed by Logic Pro8 channel 4. All 20 commanded level changes arrived.
IO5 was configured only as an input throughout these tests. The clock is the
existing Tigard UART wire to PIN21. Captures use 10 MS/s and the 3.3 V IO setting.
Only the counter's least significant output on IO14 was observed.

| Enabled stimulus | UART baud | Bytes | Expected edges | Source probe | Normal CLI |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0x55 | 115200 | 320 | 1600 | 1600 | 1600 |
| 0xaa | 115200 | 320 | 1280 | 1280 | 1280 |
| 0x00 | 115200 | 320 | 320 | 320 | 320 |
| 0xff | 115200 | 320 | 320 | 320 | 320 |
| 0x55 | 9600 | 64 | 320 | 320 | 320 |
| 0x55 | 1000000 | 1000 | 5000 | 5000 | 5000 |
| Idle | 115200 | 0 | 0 | 0 | 0 |

Each generated image passes 8840 transitions. Both also produce zero edges
when enable is asserted with the clock already high, and zero edges from the
5000-edge fast stimulus while disabled. Before an enabled capture, a falling
and rising clock pair samples the enable and settles the counter. Each stimulus
waits 1.2 seconds after capture creation so acquisition starts before transmission.
The fastest UART pattern supplies a 500 kHz clock.

The native witness uses gate/buffer 0 and an eight-bit counter at X19Y12.
Verified standard-loader repeats distinguish the modes: asserting enable while
clock is high produces one edge in mode 0 and zero in mode 1. Both enabled
witnesses count all 1600 edges from 320 bytes of 0x55. Mode 1 counts zero while
disabled. The mode-1 image differs in payload byte 66170, mask 0x10, and its CRC.
Vendor `ENA_REG_MODE` parameter builds previously produced identical binaries;
this remains a functional physical-field witness, not a vendor parameter differential.

The uploaded source probe is SHA-256
`eec11296200fe9b1d438e5b4c769937f0e4d2770ebc9a82cea8c0e4b168b3c57`.
The independently generated normal CLI image is
`6e357c31cd021d91e654cfd8712b49f50f6f741f9cd5a6c91b906f65ac5613c3`.
Both are unmodified engine output. Their CRCs, raw captures and hashes are
verified by `python3 check-results.py`.

Processor startup also passes with PIN21 held low and enable zero throughout
normal CLI upload. The alive marker at 0x20001020 was explicitly cleared and
read back as zero first. After startup it is 0x50494e43, fabric status is
0x000f0002 and CLK_CNTL is 0x76. The processor starts independently of the
stopped gated clock. No persistent programming was performed.

Earlier captures used a compound Tcl reset/load command without a verifiable
image transfer. They are retained under `diagnostics-before-verified-load/`
and excluded from acceptance. The accepted runs use individual standard-loader
commands and retain the 99944-byte transfer, 532-byte loader transfer, device
identity and configuration-status checks. A separate CLI attempt encountered
an occupied USB interface before upload; the verified run follows debugger
shutdown and passes. Those failed diagnostics establish no hardware result.

## Source ownership and checks

The extension retains the existing authenticated PIN21 corridor and adds an
independent PIN5 path. Its first hop is the exact empty-CFG
InputMUX02-to-BufMUX01 edge in the RRG. The other four edges have 31 authenticated
selector bits, including zero bits and the OMUX14 enable. Both physical pads,
all corridor wires and their PIPs have exclusive owners. The gate mode bit
belongs to the clock writer. Shared clock/enable nets, data fanout, wrong pads,
foreign route aliases and incomplete or substituted routes are refused.

The engine passes 124 unit tests and all four unchanged golden builds. The
full parity run passes the preceding 1235 tests; the new enable test passes
separately after correcting its mutation to use the exported net bit IDs.
That gives coverage of all 1236 parity tests. The initial failure and passing
repeat are retained. Engine, board configuration and CLI Clippy pass with
warnings denied. Board configuration passes 56 tests. The host AG32 CLI check
passes against the compiled release CLI, including pin-only-engine refusal,
gate request generation, bundled SDK, relocation and persistent-boot refusal.
The release record retains the later full combined-tree run, all 1236 parity
tests, reproducible archives and downloaded-package checks.

The bounded contract is Q32, PIN21, IO5, buffer 0, at most 500 kHz, and ordinary
flip-flops at X19Y12. Processor connections, BRAM and additional domains remain
outside it. Enable must be stable around the falling edge. A stopped-high clock
does not sample a new enable. The digital captures do not quantify setup/hold,
short pulses, jitter, electrical limits or voltage/temperature corners.

## Runtime impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Diretta Q32 SRAM, bounded registered gate | Hardware-passed source probe and normal source CLI, including stopped-clock startup | Unsupported AG32 adapter | Unsupported AG32 adapter | Unsupported AG32 adapter | Generation, capability refusal, relocation and bundled SDK passed; managed packaging and hardware passed in the linked release record | SRAM only, no persistent boot change |
| Diretta Q32 persistent boot | Unsupported by this clock profile | Unsupported | Unsupported | Unsupported | Refused before probe access | Existing recovery unchanged |
| Other packages or clock/enable routes | Unsupported by this profile | Not affected | Not affected | Not affected | Rejected | Not affected |
