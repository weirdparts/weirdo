---
title: "USB-PD"
---

The CH32X035 has a USB-PD PHY on PC14 (CC1) and PC15 (CC2). weird-hal can use
it as a sink, which asks a USB-C PD charger for a fixed voltage. It cannot
source power. A 5 V contract has been tested on CH32X035C8T6.
Higher voltages, hard resets and detach remain untested.

This page is for **custom boards with CC1 and CC2 routed to the PHY**.
[Chiare](/boards/chiare/) has discrete pull-downs on the connector.
Its CC lines do not reach PC14 and PC15. Leave `[usb_pd]` out.

:::danger
**Check VBUS before you raise the voltage**

On a board that routes VBUS directly to a header, the negotiated voltage
also reaches every load on that header.
Never request more than `board::USB_PD_MAX_MV`. Raise that limit only after
checking everything connected to VBUS.
:::

## Board requirements

The chip has no internal Rd pull-downs. Fit 5.1 kΩ from CC1 and from CC2 to
ground. Then declare the PHY in the board definition:

```toml
[usb_pd]
max_mv = 5000
```

`max_mv` is the highest VBUS voltage that the board, and anything attached to
VBUS, tolerates. It takes 5000 to 20000 mV in 50 mV steps. It becomes
`board::USB_PD_MAX_MV`, and the sink caps every request at it. The section
also reserves PC14 and PC15. Without it they are ordinary GPIO.

Weirdo refuses `[usb_pd]` at a 16 or 8 MHz CPU clock. Run at the default
48 MHz. The compact sink checks for it when it starts, and the USB console
needs it too.

## Choose a sink

| | Compact sink (`pd-sink`) | `usbpd` crate (`usbpd`) |
| --- | --- | --- |
| Flash | About 5 KiB | About 36 KiB beyond the USB console |
| Runs in | The USBPD interrupt, with a `poll()` every few milliseconds | An async policy engine you drive from a task |
| Time driver | Either; SysTick by default | Forces `time-driver-tim2` |
| Requests | Fixed supplies only | Whatever your policy implements |

The two features conflict, because both own the USBPD interrupt. Start with
the compact sink unless you need a policy it cannot express.

## Compact sink

```rust
let p = board::init();
let Ok(mut dog) = watchdog::Instance::take().unwrap().start(2000) else {
    unreachable!()
};
let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
let mut sink = Sink::start(p.USBPD, p.PC14, p.PC15, board::USB_PD_MAX_MV);
sink.request(board::USB_PD_MAX_MV, 1000);
loop {
    Timer::after_millis(10).await;
    sink.poll();
    let events = sink.take_events();
    let status = sink.status();
    dog.feed();
}
```

Enable weird-hal's `pd-sink` feature. `weird_hal::pd::Sink::start` starts the
PHY and attaches if a source is present. Then:

- `request(mv, ma)` asks for a fixed supply. The sink caps the request at the
  `max_mv` you passed to `start`.
- `status()` reports the state, PD revision, contract, number of source PDOs
  and hard resets. `source_pdo(i)` returns one offered PDO.
- `take_events()` returns the event bits since the last call: contract, hard
  reset, capabilities, detached, rejected, soft reset.
- `poll()`, or `pd::service()`, runs the SinkWaitCap, SenderResponse and
  PSTransition timers, Wait retries, application requests and detach checks.
  Call it every few milliseconds.

The USBPD interrupt answers GoodCRC about 30 µs after each message, sends the
Request and follows Accept and PS_RDY. A 5 V contract therefore needs no
executor or polling. Each transmission busy-waits in the interrupt for its GoodCRC, a few
milliseconds at most.

How it negotiates:

- It requests only fixed supplies, never above the board limit, and starts at
  5 V. A rejected first request falls back to 5 V.
- A new offer, a soft or hard reset, a transmit failure and detach all end the
  contract before the sink reports anything else.
- Two unanswered hard resets leave the sink at the Type-C 5 V default.
- PD 3 sink-initiated requests wait for SinkTxOK.
- A hard reset drops VBUS and restarts a bus-powered board.
  Only self-powered boards see the `HARD_RESET` event.

The compact sink needs the default 1 MHz Embassy tick. It works with either
time driver because it never uses upstream's SysTick `Delay`.

## The usbpd crate

With the `usbpd` feature, `weird_hal::usbpd::Driver` adapts upstream
ch32-hal's async PHY to the [`usbpd`](https://crates.io/crates/usbpd) sink
policy engine. You bind the interrupt and supply the device policy:

```rust
bind_interrupts!(struct Irqs {
    USBPD => weird_hal::usbpd::InterruptHandler<peripherals::USBPD>;
});
let mut driver = weird_hal::usbpd::Driver::new(p.USBPD, p.PC14, p.PC15, Irqs);
let mut sink: usbpd::sink::policy_engine::Sink<_, Timer, _> =
    usbpd::sink::policy_engine::Sink::new(&mut driver, policy);
```

The `usbpd` engine needs about 36 KiB of flash beyond the USB console, so the
`usb-pd-engine` example uses the whole 62 KiB chip. `usbpd` implies
`time-driver-tim2`, because upstream's USB-PD PHY reset busy-waits with
`ch32_hal::delay::Delay`. TIM2 PWM is therefore unavailable in these
builds.

## Arduino

Boards with `[usb_pd]` get `weird::UsbPd` from `weird/UsbPd.h`:

```cpp
#include <weird/UsbPd.h>

weird::UsbPd pd;

void setup() {
    pd.begin();
    pd.request(5000, 1000);
}

void loop() {
    pd.poll();
    if (pd.hasContract()) {
        Serial.println(pd.millivolts());
    }
}
```

It offers `begin`, `request(mv, ma)`, `millivolts`, `milliamps`,
`hasContract`, `sourcePdo`, `hardResets` and `poll`, with `onHardReset` and
`onContract` callbacks. The runtime also calls `poll` from `delay`, `millis`
and `micros`. The PHY starts only at `begin()`. Until then, CC carries only
the board's Rd and VBUS stays at 5 V.

Weirdo links the sink only into sketches that call `weird_usbpd_*` (C ABI
version 8).

## Rules for a safe policy

- Never request more than `board::USB_PD_MAX_MV`.
- A hard reset or detach returns the source to 5 V. Treat a recorded contract
  as invalid from that point.
- Start a watchdog. A hung application otherwise leaves the last negotiated
  voltage on VBUS. Both examples use a 2 s watchdog.
- Do not deep-sleep while holding a contract. The PHY cannot answer while the
  chip is stopped, so a source message goes unacknowledged. The source's hard
  reset can then briefly remove VBUS. weird-hal does not offer USB-PD wake
  (EXTI 29).

## Source and dual role

Weirdo implements sink mode only. A source design would need all of the following.

- a VBUS-enable switch that defaults off when the MCU resets or hangs
- VBUS discharge and sensing to reach vSafe0V and vSafe5V within the
  hard-reset timings
- overcurrent protection
- an independent supply

Firmware cannot verify any of that, and no hardware exists to test it. So
there is no `vbus_enable` configuration and no HAL source path.

## Flash cost

| Image | Bytes |
| --- | --- |
| Rust `usb-pd`, compact sink | 32160 |
| Rust `usb-pd-engine`, `usbpd` 3.0 | 61192 |

## Status

With a CH32X035C8T6 connected to a host port offering only 5 V, both sinks
negotiated and held a 5 V / 1 A contract with no hard resets while USB and the
watchdog ran. The `usbpd` engine ran first, then the compact sink (PD revision
3, from a single 5 V 1.5 A PDO, over two minutes). Higher voltages, hard-reset
handling and detach are untested. Arduino `UsbPd` is build-only.
See [status](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md).
