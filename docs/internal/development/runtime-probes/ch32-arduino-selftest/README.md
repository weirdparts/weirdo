# CH32X035 Arduino peripheral self-test

Hardware checks for the CH32 Arduino bindings on the example board
(`examples/ch32x035/boards/splitflap-module.toml`) that need no wiring. Pad
levels are read back from GPIO INDR. UART RX bytes and EXTI edges are made by
switching an input's internal pull. Port A pull-downs work; on port B only the
pull-ups take visible effect (see the validation record).

The board's 28 KiB application partition holds one test group at a time. Set
`TESTS` in `src/main.cpp`: 1 ADC, 2 PWM, 4 EXTI, 8 UART, 16 storage (build with
`--env storage`), 32/64/128 pull probes. Flash, then send `t` and read the
results:

```sh
weirdo flash --initiate --port /dev/cu.usbmodem1101 [--env storage]
docs/internal/development/loader/target/debug/weird-ch32-reset-check \
  /dev/cu.usbmodem1101 read:0.5 send:t read:4
```

Each line is `<id> ok|FAIL <value>`, ending with `PASSED 0` or `FAILED <n>`.
IDs: 1–2 ADC (VBUS raw, non-ADC pad refused); 3–8 PWM on PB12 (open, 25%,
75%, 100%·1000 + 0%, back to digital); 9–16 EXTI (PA0 change/falling/detach,
level refused, `noInterrupts`, PB11 rising on EXTI15_8); 25–34 UART2 on
PA2/PA3 at 1200 baud (refused routes, open, TX idle, TX low, flush, RX count,
RX bytes `0x55A3`, close, pads returned) and 80–86 its register dump; 35–47
storage (open, 256-byte blocks, 4 blocks, persisted counter, erase, program,
read back, bit clearing, bit setting refused, bounds, neighbour kept, counter
write).

Storage writes only the data partition at 0x6C00–0x7000, inside the board's
original application region. Staging and settings above 0x7000 are untouched.
