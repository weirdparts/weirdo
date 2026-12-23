---
title: "Analog"
---

The CH32X035 has a 12-bit ADC, two op-amps with an internal programmable-gain
amplifier (PGA), three comparators and touch-key sensing on the ADC pads.
Touch keys and the ADC have run on hardware. The op-amps and comparators have
passed only a self-test without external wiring. See [status](#status).

## ADC

`weird_hal::adc::Adc` reads ADC1 on a channel chosen at run time. The pads
with ADC channels are PA0 to PA7 (channels 0 to 7), PB0 and PB1 (8 and 9),
plus PC0 and PC3 on QFN28. `Adc::configure_pad(pad)` sets a pad to analog and
returns its channel. `Adc::read(channel)` returns a raw 12-bit sample.

In Arduino, `analogRead(pin)` reads the same pads at 12 bits with VDD as the
reference.

:::caution
The datasheet says ADC channels 3, 7, 11 and 15 do not work on parts whose lot
number has 0 as its fifth digit from the end. Channel 3 is PA3, which is also
OPA1's OUT0.
:::

## Op-amps

| Unit | Non-inverting input | Inverting input | Output |
| --- | --- | --- | --- |
| OPA1 | PB0, PB8, PB4 | PA6, PB6, PA1 | PA3 (ADC 3), PB5 (no ADC) |
| OPA2 | PA7, PB3, PB7 | PA5, PB1, PA1 | PA4 (ADC 4), PA2 (ADC 2) |

`weird_hal::opa::Opa::new(p.OPA)` owns the block. `open_opamp(unit, config)`
takes an `OpampConfig` with a non-inverting pad, an output pad and a
`Feedback`:

- `Feedback::Pin(pad)` makes the inverting input a pad. Wire it to the output
  for a follower, or through resistors for gain, or leave the loop open to use
  the op-amp as a comparator. There is no internal unity-gain follower.
- `Feedback::Pga(Gain::X4)` through `Gain::X32` uses the internal
  non-inverting PGA. The datasheet gives ±1 % gain error while the input stays
  below VDD / (2 × gain − 1), and 400 µA output drive.
- `Feedback::PgaReferenced` is the x16 PGA with its ladder returned to PA1
  instead of ground. With PA1 grounded the gain is 16.

To sample the output, get the output pad's channel with
`Opamp::adc_channel()`, then call `Adc::read`.

## Comparators

| Unit | Positive input | Negative input | Output |
| --- | --- | --- | --- |
| CMP1 | PC19 (SWD), PA0 | PC3, PA23 | PA1 |
| CMP2 | PA12, PA11 | PA22, PC3 | PB2 |
| CMP3 | PA13, PA14 | PA2, PC3 | PB3 |

`open_comparator(unit, ComparatorConfig { positive, negative, hysteresis })`
drives the comparator's output pad high while the positive input is above the
negative one. `hysteresis` adds about ±24 mV (datasheet typical).
`Comparator::read` and its `embedded-hal` `InputPin` read the level back from
the output pad.

For edge callbacks, listen on `output_pad()` with `gpio_irq`, which uses that
pad's EXTI line. The hardware has no output-polarity bit. To invert, select
the opposite edge.

### Package limits

PC3 is bonded only on QFN28. PA11 to PA14, PA22, PA23 and PB2 are bonded only
on LQFP48. On QFN28, that leaves only CMP1 (PA0 against PC3, output PA1).
QFN28 bonds PB5 to the PB1 pad, and Arduino and C code do not offer PB5
there.

### Not offered

- The TIM2 capture route, because TIM2 can run the time driver.
- The TIM1 break route (TIM1 `CTLR1.CMP_BK`), because WCH's header and library
  do not say which comparator feeds it.
- The OPA polling unit, and the OPA interrupt, break and reset outputs that
  depend on it.

Pad routes come from the CH32X035 datasheet (V2.0) pin table. Register fields
come from WCH's header and peripheral library, because the reference manual
was not available when this was written.

## Touch keys

A touch key is an ADC pad with nothing but a pad or wire on it. The ADC
charges the pad for a set time, then samples it. A finger adds capacitance, so a touch
lowers the reading.

:::tip
Keep the pad untouched while a touch key opens or calibrates. Calibration
picks the charge time from the untouched reading.
:::

`Adc::touch(channel, charge, discharge)` takes one measurement, with `charge`
and `discharge` in ADC clock cycles. The driver enables touch mode only for
that conversion, so `Adc::read` keeps working on other channels.

### Calibration

The example charge time (`touchkey::CHARGE`, 0x80) can saturate a pad.
In one LQFP48 test an untouched PA0 read 4079 to 4080 of 4095, which
leaves a finger nothing to lower. So weird-hal calibrates the charge time per
pad.

`Adc::calibrate_touch(channel, discharge)`, or the pure `touchkey::calibrate`,
tries charge times from 1 to 1024 cycles, about ×1.4 apart. It keeps the one
whose untouched reading is nearest 40 % of full scale, and accepts readings
from 25 % to 85 %. The C ABI and Arduino calibrate when a key opens and on
request.

A finger on the pad during calibration lengthens the charge time. The 40 %
target keeps the bare pad below the rail afterwards. The key still works, with
less margin.

### Filtering

`touchkey::Filter` debounces raw counts against a baseline:

- The first sample seeds the baseline. Take it with the pad untouched.
- A touch is a drop of more than the threshold (default 150 counts) for three
  samples in a row (the default debounce). Release needs the drop to fall
  below half the threshold for the same number of samples.
- While clearly untouched, the baseline tracks slow drift.
- A rise past the threshold means the baseline was taken under a finger. The
  filter re-seeds the baseline there and releases the key.

In a bench test, a fingertip lowered the reading by 20 to 50 %, with
untouched noise spanning about 55 counts. The size of the drop depends on the
pad, the wiring and the charge time, so measure your board before you choose
a threshold.

## Arduino and C

Arduino gets `weird::OpAmp`, `weird::Comparator`, `weird::TouchKey` and
`touchRead(pin)`. `TouchKey` has `calibrate()`, `configure(threshold,
debounce)` and `setTiming()`. `touchRead` returns raw counts and calibrates
when the pin is first used. Pins are pad IDs.

```cpp
weird::OpAmp amp;
amp.begin(2, 7, WEIRD_NO_PIN, 4, 8);   // OPA2: PA7 x8 onto PA4
weird::Comparator cmp;
cmp.begin(1, 0, 23, true);             // CMP1: PA0 vs PA23, output PA1
cmp.attach(onEdge, weird::Comparator::Rising);
uint32_t counts = touchRead(0);        // PA0
```

`OpAmp::begin(unit, positive, negative, output, gain)` takes these gains:

- 0 for an external inverting pad
- 4, 8, 16 or 32 for the PGA, with `negative = WEIRD_NO_PIN`
- 16 with `negative = 1` (PA1) for the referenced ladder

The C ABI adds `weird_opamp_*`, `weird_comparator_*` (with `_irq`) and
`weird_touchkey_*` (including `_calibrate` and `_set_timing`) under the
`analog-front` FFI feature. Weirdo links that group only into sketches that
call it. A sketch using all three classes and `touchRead` measured about
30.8 KB on both parts. That is more than the 28 KiB custom-board scaffold
partition. See [flash budget](/chips/ch32x035/flash-budget/).

## Status

ADC readings have been checked on both packages without meter calibration.
Comparator and op-amp self-tests and a touch press and release passed on
LQFP48. QFN28 hardware coverage is limited to the ADC. Test comparator
hysteresis and gain with a known input before relying on either result.
