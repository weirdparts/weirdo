---
title: "Storage and watchdog"
---

## Internal flash storage

You can keep settings and small files in a raw data partition of the chip's
internal flash, above the application. The Chiare preset already reserves
the last 2 KiB for storage. For a custom board, check your existing layout
and declare the partition in `weird.toml`. This example reserves 1 KiB.

```toml
[env.prototype.flash.application]
offset = 0
size = 27648

[env.prototype.flash.filesystem]
offset = 27648
size = 1024
```

The partition must lie above the application and inside 62 KiB, in whole
256-byte pages.

`weirdo flash` leaves the partition untouched, and `weirdo info flash` prints
the configured layout. `weirdo erase --yes` clears it along with the
application.

### Rust

```rust
let mut storage = board::storage(p.FLASH);
```

`board::storage` returns a `weird_hal::flash::Storage`, an
`embedded-storage` `NorFlash` over the partition. It mounts no filesystem.

- Offsets are relative to the partition.
- Erase and program work on 256-byte pages, and each page operation masks
  interrupts for a few milliseconds.
- `Storage::program` has NOR semantics. Bits only go from 1 to 0. It accepts
  any byte range, but the chip programs only whole pages, so a partial-page
  program erases and rewrites its page.
- The driver refuses a partition below the running image's end.

:::caution
If power fails during a partial-page program, the page's other bytes can be
lost. Write whole pages if that matters.
:::

### Arduino

`weird::Storage` and `LittleFSFS` use the `flash.filesystem` partition with
256-byte blocks (`weird_storage_block_size`). LittleFS needs at least two
blocks, and 1 to 2 KiB is enough for small settings files. LittleFS costs about
20 KB of flash, so check the [flash budget](/chips/ch32x035/flash-budget/)
before you add it.

## Watchdog

```rust
use weird_hal::watchdog;
let Ok(mut dog) = watchdog::Instance::take().unwrap().start(2000) else {
    unreachable!("2 s is a valid timeout")
};
loop {
    dog.feed();
    // work
}
```

`weird_hal::watchdog` drives the independent watchdog (IWDG) with
`Instance::take()`, `start(ms)` and `feed()`. It also provides `reset()` for a
software reset and `reset_flags()` for the cause of the last reset (pin, power
on, software, watchdog, window watchdog, low power).

- The IWDG counts an internal low-speed clock of about 47 kHz, so timeouts are
  approximate. The driver converts with a nominal 48 kHz.
- Firmware cannot stop it once started.
- A reset into the ROM loader stops it, so a running watchdog does not interrupt USB
  programming.
- Watchdog resets count toward crash-loop ROM entry. Start the watchdog early
  and a hang with interrupts masked also becomes recoverable. See
  [crash reports](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/usb-and-recovery.md#crash-reports).

Arduino has `weird::Watchdog` with `begin(timeoutMs)`, 5000 ms by default.

## Status

On both packages, hardware tests cover storage
write, read, erase and persistence across a reflash. They also cover the
watchdog, software reset and reset cause. Watchdog timing was about ±50 ms measured from
the host on G8U6. On C8T6, Arduino LittleFS tests covered formatting,
remounting and keeping a 300-byte file and a counter across runs
and a reflash. See [status](https://github.com/weirdparts/weirdo/blob/main/docs/reference/chips/ch32x035/status.md).
