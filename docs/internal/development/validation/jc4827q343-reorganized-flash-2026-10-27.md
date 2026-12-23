# Q343 reorganized example firmware, 2026-10-27

Programmed the current persistent interactive example using the installed Rust
CLI and its relocated flash payload. Board: Guition JC4827Q343, D121BAV.
Environment: `q343-flash`, 396 MHz CPU, 4 KiB SRAM stack reserve.

Application AIC: 15,888 bytes.
SHA-256: `8e124e90be0a2bd5ee3284de0d005be62d5f6be8ef4fe39f77a86d4ac4d17be0`.

The ROM accepted and verified the 15,376-byte SRAM flash agent. Its baud
handshake passed at 460800. Weirdo programmed and verified sectors `0x001000`,
`0x002000`, `0x003000`, and `0x000000`, then exited successfully. No automatic
backup was taken; `dump` remains a separate command.

Transcript: [flash log](jc4827q343-reorganized-flash-2026-10-27.log).
The owner confirmed that the updated demo worked after RESET. A receive-only
115200-baud [capture snapshot](jc4827q343-reorganized-runtime-2026-10-27.log)
contains 57 UI status lines, all reporting status 1, with advancing frame
and heartbeat counters. The reported peak was four simultaneous contacts;
release counters advanced and active contacts returned to zero. This capture
does not establish a new five-contact hardware test. BOOT recovery on this exact
image was subsequently verified: with SD removed and BOOT held across RESET,
`weirdo info` connected to the D12x ROM and reported boot stage 0. See the
[recovery transcript](jc4827q343-reorganized-recovery-2026-10-27.log).
