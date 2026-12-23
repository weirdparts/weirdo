# CH32X035 option bytes (PA21 RST/GPIO), 2026-11-11

Status: read hardware-tested on the ch32-pico (`USER 07`: PA21 is RST with the
128 µs filter, read and write protection off;
[log](ch32-pico-option-bytes-read-2026-11-11.log)). No option byte has been
written on hardware.

## Sources

- USER bit layout: WCH EVT `ch32x035_flash.h`/`.c` (`OB_IWDG_SW` 0x01,
  `OB_STOP_NoRST` 0x02, `OB_STDBY_NoRST` 0x04, `OB_RST_EN_DT128us` 0x00,
  `OB_RST_EN_DT1ms` 0x08, `OB_RST_EN_DT12ms` 0x10, `OB_RST_NoEN` 0x18;
  `FLASH_UserOptionByteConfig` sets bits 7:5 and writes `~USER` as nUSER).
- ROM command shapes: vendored wchisp `READ_CONFIG`/`WRITE_CONFIG`, mask 0x07
  with 12 bytes, as in upstream `unprotect`. Upstream's X03x device file gives
  RST_MODE 01/10 as "Error" and a reset value 0xffff5aa5 whose nUSER is not a
  complement; both disagree with WCH's SDK, so neither is used.
- wchisp's `Response::from_raw` never yields `Err`, so `is_ok()` checks
  nothing. The helper checks the WRITE_CONFIG status byte and always reads
  back.

## Open questions for the first hardware read

1. Does READ_CONFIG on the X035 ROM report the stored option bytes with
   complements (as WCH's flash layout has them)? If nUSER is not `!USER`, the
   helper refuses writes and the flash check; the decoder must be revisited.
2. Does the read-back after WRITE_CONFIG show the new value before a reset?
   The helper reports "acknowledged but unchanged" separately.
3. The factory RST_MODE filter value on the ch32-pico (record it before any
   write so the restore uses the same `--reset-delay`).

## Impact

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| ch32-pico catalog (C8T6), internal flash | not affected: no `[option_bytes]`, identity unchanged | not affected | not affected: pad 21 in the table but not added | unsupported: flash size | `option-bytes` read; `--reset-pin gpio` refused | BOOT + RESET unchanged |
| Local C8T6 board, `reset_pin = "gpio"` | build-only: PA21 via `board::pin!` (`check-ch32.sh`) | build-only (shares board.rs) | build-only: pad 21 added under `weird_reset_pin_gpio` | unsupported | build-only: flash checks RST_MODE before erase; host tests | pending: BOOT held at power-on, 1200 baud, restore procedure |
| Local C8T6 board, `reset_pin = "reset"` | build-only | build-only | not affected | unsupported | build-only: flash check | as catalog |
| G8U6 (QFN28) | not affected: `[option_bytes]` refused | not affected | not affected | unsupported | `option-bytes` read only; writes refused | not affected |
| D121 boards | not applicable: `[option_bytes]` refused | not applicable | not applicable | not applicable | `option-bytes` refused | not affected |

Host tests: helper `option_bytes` (decode, complements, RST_MODE-only change,
protection/complement refusal, mismatch exit), helper and Weirdo CLI parsing,
board-config PA21 validation and identity, Weirdo request refusal and the
flash fix-up text.
