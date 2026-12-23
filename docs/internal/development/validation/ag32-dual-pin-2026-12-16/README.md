# Two independent external clocks on Diretta Q32

The source compiler and CLI now clock separate registers from PIN21 and
PIN5. Either input can also drive the full-word writer of a 512 × 18 RAM at
X13Y4 while the other clocks its synchronous reader. The Diretta passed
both directions with the writer stopped before readback.

| Scope | Status |
| --- | --- |
| Diretta Q32, blocking Rust, experimental DAP SRAM | Three CLI builds and volatile loads, application marker `50494e43` after board init |
| PIN21 / U0_RX, buffer 0 | UART-driven bursts at 6 MHz, plus a slower concurrent counter test |
| PIN5 / IO5, buffer 1 | Single steps via Tigard SRST. No rate limit established |
| RAM | One uninitialized X13Y4 array, port B writes full words, port A reads |
| Other clocks and crossings | No IO5 gate in this mode, third clock, general register crossing or guarantee for simultaneous same-address access |
| Deployment | Local Apple Silicon development package. The published R2 package lacks this profile |
| Other runtimes and boot paths | No change to startup, flash, HAL, executor, C ABI or board defaults |

## Reproduce

Use a source build of the CLI. Start with `weirdo init demo --board diretta
--runtime rust` and copy the contents of [project](project/) over the generated
project. Use the matching source board configuration crate. Set
`WEIRDO_AG32_FABRIC` to the extracted package directory. Check for
`pin_clock.second_pin = 5` in the engine capabilities.

```toml
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 6000000, second = "IO5" }
lut_adders = true
```

The generated wrapper reserves both pins and connects `clk` and `clk2` on
each core. The processor uses its own 10 MHz clock with HSE8. Build with
`weirdo build` and use `weirdo run --no-monitor` with the Tigard SWD
configuration. The probe in [probe.v](project/fabric/probe.v) writes on IO5.
Replace that file with [read.v](project/fabric/read.v) to read on IO5, or
[regs.v](project/fabric/regs.v) for the counters.

Run `python3 verify.py` here for an offline check. Pass the path to an
extracted `bin/ag32-fabric` as an argument to synthesize and route all eight
projects in empty temporary directories, compare every image byte and
repeat the 13 rejected builds. The CLI races placement seeds, so the replay
uses each winning seed from the recorded build. [projects.zip](projects.zip)
includes generated wrappers, constraints, requests, images, logs, the five
direct routes and two vendor reference builds. The verifier also checks
the three regression fixture hashes and the 43-build package smoke test.

## Physical routing

The two vendor builds constrain the clock buffers to X22Y4 slots 0 and 1.
Both decoded images agree on the 31 PIN5 selector bits. From the pad,
the fixed connection reaches X21Y3 BufMUX01. Select RMUX19, X21Y4
RMUX88, OMUX14 and X22Y4 IOMUX02 in order. The registered gate uses
RMUX89 and IOMUX01 instead. The routes share the pad and cannot coexist.

After synthesis the compiler keeps the second pad as a dedicated buffer
input. Placement uses one logical tree with separate register classes.
The verifier checks the physical clock at every occupied register tile in
the direct designs. Register selectors are 0 and 1. RAM selectors are
{0, 7} for PIN5 writes and {1, 6} for PIN5 reads. The compiler also checks
the register and RAM data paths through LUTs before and after routing.
A shared timing report cannot establish an independent PIN5 speed limit.

At payload offsets 67214 and 67330 the images set mask 0x10. They also
set mask 0x04 at 68489. The negative control clears only the first pair
and repairs the CRC. The PIN21 reader then produces only frame markers,
and the PIN5 reader produces no transitions. The experiment tests the
pair together. It does not isolate either bit individually.

## Board observations

Logic Pro 8 recorded IO14 on digital channel 4 at 10 MS/s. Each 51,200-byte
UART burst of 0x55 at 12 Mbaud supplies 256,000 rising edges on U0_RX.
The [Tigard GPIO control](../ag32-pin-gate-2026-12-10/tigard-enable-control.cfg)
steps IO5 low to high and back, with 1 ms host sleeps plus command latency.
Only IO14 was recorded. Pulse counts on the inputs come from the stimuli.

* The writer fills all 512 addresses once. With 560 IO5 steps or one UART
  burst for writing, the stopped reader produced zero transitions. Hold
  PIN21 low with UART break until IO5 has finished writing. Releasing it
  early allows a read of uninitialized memory. The early-release control
  missed the first transition (16,249), then repeated with all 16,250.
* A 1,024-cycle read frame checks 512 words. Every eighth match toggles
  IO14, and eight marker increments add one toggle even on a failed frame.
  Direct and CLI PIN21 readers produced 16,250 transitions over 250 frames.
  The verifier checks every interval. With 2,048 IO5 steps the reversed
  reader produced 130 transitions in two frames. Inverting one expected
  bit on every word left only 250 and two markers respectively.
* The counters XOR bits 7 and 2 at the output. A PIN21 burst produced
  2,000 transitions, 256 IO5 steps produced 64, and 64 steps on each
  side of the burst gave 2,032. The separate simultaneous run used 115,200
  baud and 128 IO5 steps and also produced 2,032. The XOR is for observation
  only. Neither counter samples the other.
* The [refusals](refusals.zip) exercise wrong pads, fanout, clock as data,
  gate conflict, extra or missing clocks, wrong site or rate and register,
  address and write-data crossings. Each failed without an image.
* After the probes the original-cycle `wbig12` SRAM image matched all ten
  [baseline rounds](../ag32-read-policy-release-2026-12-10/managed/wbig12/rounds.txt).
  No flash was written.
