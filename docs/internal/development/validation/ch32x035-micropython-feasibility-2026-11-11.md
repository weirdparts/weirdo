# CH32X035 MicroPython feasibility, 2026-11-11

Question: can MicroPython with an on-device REPL run on the CH32X035 (QingKe
V4C, RV32IMC, 63488 bytes of flash, 20480 bytes of SRAM) behind a USB console
on the ch32-pico? These are size measurements only. Nothing was flashed or run,
and no serial port or USB device was opened.

**Verdict: no.** The smallest upstream build that keeps the compiler, the
friendly and raw REPL and Ctrl-C is 66362 bytes. That is 2874 bytes more than
the whole chip before any console, startup code or `machine` module is added. RAM is
not the limit. The only MicroPython layout that fits moves the compiler to the
host (see [What would change the answer](#what-would-change-the-answer)). It was
not implemented. Weirdo still refuses `--runtime micropython` for CH32 and now
cites the 66362-byte figure.

## Method

| Item | Value |
| --- | --- |
| Probe | [`runtime-probes/ch32-micropython-size`](../runtime-probes/ch32-micropython-size/): `measure.sh` (VM rows), `console.sh` (console rows), `save-restore.S` |
| MicroPython | Managed toolchain 2026.11.02 source, upstream `0fd6c573ea815774668bbb16b8e197c8822368b2`, `ports/minimal` structure, `MICROPY_CONFIG_ROM_LEVEL_MINIMUM` |
| Compiler / linker | zig 0.16.0 `clang` 21.1.0, `--target=riscv32-unknown-none-elf -march=rv32imc -mabi=ilp32 -mcmodel=medany`; rust-lld (LLD 22.1.2, Rust 1.95.0) `--gc-sections` |
| Common flags | `-std=c11 -g1 -DNDEBUG -ffunction-sections -fdata-sections`, newlib 4.6.0 headers only, `string0.c` and MicroPython `printf.c`, no libc binary |
| Flash figure | `.text + .rodata + .data` of the linked ELF (`.data` is 0 in every VM row); console rows use `llvm-objcopy -O binary` length |
| Rust console | `console-rust/`: `weird-hal` `ch32x035c8t6` + `usb` (no `panic-handler`), `opt-level = "z"`, LTO, `panic = "abort"`, ch32-pico board configuration, C echo stub |

The 2026-11-06 rows in the [SDK record](ch32x035-sdk-support-2026-11-05.md#15-micropython-size-levers-and-flash-budget)
were reproduced with the newer toolchain: `repl-smallest` is 66350 bytes
(66342 before; the 8 bytes are `.rodata`). `-msave-restore` now links the
bundled `save-restore.S` (96 bytes, compressed) instead of an external libgcc
object.

## 1. Most aggressive REPL-capable VM

All rows use `-Oz -msave-restore -flto -fno-jump-tables`, lld `-O2 --icf=all`,
`MICROPY_ERROR_REPORTING_NONE`, no frozen modules or extra qstr pool, and no
`import` from a filesystem, no `sys` and no `eval`/`exec`. Integers are small
ints only (`MICROPY_LONGINT_IMPL_NONE`), with no float or complex. These are the
MINIMUM-level defaults. The compiler, `pyexec` friendly and raw REPLs and
readline are kept. Each lever was measured against `repl-smallest` (66350):

| Lever | Flash | Change | Row |
| --- | --- | --- | --- |
| Machine outliner forced off | 67852 | +1502 (the outliner is already on by default under LTO at `-Oz`) | `repl-no-outliner` |
| LTO at `--lto-O1` | 66900 | +550 | `repl-lto-o1` |
| `-fshort-enums` | 66516 | +166 | `repl-short-enums` |
| `MICROPY_GC_CONSERVATIVE_CLEAR=0` | 66392 | +42 | `repl-no-gc-clear` |
| `MICROPY_READLINE_HISTORY_SIZE=1` | 66328 | -22 | `repl-history-1` |
| `MICROPY_KBD_EXCEPTION=1` (Ctrl-C, required for a usable REPL) | 66382 | +32 | `repl-kbd` |
| ROM text compression | n/a | refused with `ERROR_REPORTING_NONE` (`py/misc.h`); 550 bytes at TERSE (step 15) | |
| History 1 + Ctrl-C (**port floor**) | **66362** | +12 | `repl-port-floor` |

Earlier levers (step 15) still hold: `-Oz` -6800, `-msave-restore` about -3000,
LTO about -2000, error reporting NONE -4374, no frozen module -942, no external
import -1872, no `sys` -394, no `eval`/`exec` -202. GCC was not re-measured. The
non-shipped `riscv32-esp-elf-gcc` 14.2 result of 65460 bytes for the same
configuration is also over the chip.

`repl-port-floor` sections: `.text` 57094, `.rodata` 9268, `.data` 0, `.bss`
8632 (of which the 8192-byte GC heap; 440 bytes of VM state, root pointers and
readline). Largest symbols (LTO build):

| Symbol | Bytes |
| --- | --- |
| `mp_execute_bytecode` | 4572 |
| `main` (LTO inlined `mp_init`, `pyexec_*`, REPL loop) | 3224 |
| `readline` | 1612 |
| `mp_lexer_to_next` | 1404 |
| `mp_obj_str_format_helper` | 1302 |
| `rule_arg_combined_table` | 840 |
| `mp_setup_code_state` | 812 |
| `compile_for_stmt` | 802 |
| `mp_binary_op` | 784 |
| `mp_vprintf` | 760 |
| `mp_qstr_const_pool_static` | 752 |
| `mp_call_method_n_kw_var` | 738 |
| `compile_scope` | 656 |
| `mp_module_builtins_globals_table` | 584 |
| `gc_alloc` | 528 |

Per object, from the linker map of the same configuration without LTO (67222
bytes): `compile.o` 10512, `objstr.o` 7053, `runtime.o` 4168, `vm.o` 3798,
`parse.o` 3184, `objtype.o` 3075, `emitbc.o` 2400, merged string constants
2231, `lexer.o` 2166, `objlist.o` 1880, `modbuiltins.o` 1868, `objdict.o` 1850,
`qstr.o` 1803, `mpprint.o` 1725, `objexcept.o` 1672, `gc.o` 1502. Grouped:

| Group | Bytes |
| --- | --- |
| Object types and builtins | 24630 |
| Compiler, parser, lexer, emitter | 19581 |
| VM and runtime | 13767 |
| REPL, readline, pyexec, port | 3106 |
| Merged string constants | 2231 |
| qstr pool and code (215 qstrs) | 1803 |
| GC | 1560 |
| libc (`string0`, `printf`) | 534 |

Upstream has no switches left at MINIMUM for the remaining code. Removing the
whole REPL/readline/pyexec group (3106 bytes) would still leave 63256 bytes,
which only fits if no console or startup code is added.

Ordinary Python costs more. At MINIMUM there are no slices, `set`,
`enumerate`, `min`/`max`, `bytearray`, `%` formatting, `property`, multiple
inheritance, `gc` or `micropython` modules, f-strings or `async`. With the same
trims, `MICROPY_CONFIG_ROM_LEVEL_CORE_FEATURES` is 84646 bytes (`level-core`) and
BASIC is 86370 (`level-basic`). Keeping terse error messages at CORE gives 89730
(`level-core-terse`).

## 2. USB console

| Console | Flash | Static RAM | Notes |
| --- | --- | --- | --- |
| Rust usb-device + usbd-serial (weird-hal) | 16092 | 1856 | `.vector_table` 4632 (vectors, startup, the 4070-byte USBFS handler), `.text` 10838, `.rodata` 548, `.weirdo.board` 48, `.data` 24; board init, 1200-baud ROM entry; no crash records |
| Hand-written CDC-ACM prototype (C) | 2336 | 732 | `.text` 2152, `.rodata` 172, `.data` 12; includes a 46-entry vector table, startup, 48 MHz HCLK, 1 ms SysTick, standard and CDC class requests, multi-packet control IN, 128/256-byte RX/TX rings, Ctrl-C hook, 1200-baud ROM entry |

The 24 KB figure in the old refusal was the whole Arduino runtime (crash
records, FFI platform). The bare Rust console is 16.1 KB. The C prototype
compiles warning-free but was never run. It has no suspend handling or
endpoint-halt recovery and no hardware validation. A working version would
probably need 2.5–3.5 KB. Even the 2336-byte figure leaves the chip over budget.
A UART console would need an external adapter on the ch32-pico and was not
considered.

## 3. RAM

| Item | Bytes |
| --- | --- |
| SRAM | 20480 |
| VM state, root pointers, readline (port floor `.bss` minus heap) | 440 |
| C console (EP0/EP1/EP2 DMA, rings, state) / Rust console | 732 / 1856 |
| C stack (current CH32 reservation 4096; 6144 for margin) | 4096–6144 |
| **GC heap left, C console** | **15212 (4 KiB stack) / 13164 (6 KiB)** |
| GC heap left, Rust console | 14088 / 12040 |

Stack frames from `-fstack-usage`: `mp_execute_bytecode` 160, `fun_bc_call`
48 plus its `alloca` code state, `mp_call_function_n_kw` 32, `compile_node` 16,
`compile_scope` 32, `mp_parse` 160 (iterative), `parse_compile_execute` 112.
A Python call level is roughly 250–350 bytes, so 4 KiB allows about ten
nested calls under the REPL. A 12–15 KB heap is well above the 6–8 KB at
which the REPL becomes cramped. RAM would not rule MicroPython out.

## 4. Flash budget and decision

The ch32-pico catalog projects use a 61440-byte application. The budget below
uses the whole chip (63488 bytes), the largest layout possible.

| Configuration | Flash | Against 63488 |
| --- | --- | --- |
| On-device REPL floor + C CDC prototype | 66362 + 2336 = 68698 | over by 5210, before `machine`/`time` and HAL glue (about 1.5–2.5 KB more) |
| On-device REPL floor + Rust console | 66362 + 16092 = 82454 | over by 18966 |
| CORE-level REPL + C CDC prototype | 84646 + 2336 = 86982 | over by 23494 |
| REPL group removed entirely (not a usable product) + C CDC | 63256 + 2336 = 65592 | over by 2104 |
| Host-compiled bytecode REPL, MINIMUM + C CDC | 44956 + 2336 = 47292 | fits, 16196 left |
| Host-compiled bytecode REPL, CORE + C CDC | 59548 + 2336 = 61884 | fits, 1604 left (too little for `machine`) |
| Frozen bytecode only (step 15) + C CDC | 45948 + 2336 = 48284 | fits; no interactive input |

No layout with an on-device compiler fits, whatever console is used. The
gap is at least 5.2 KB (8.2% of the chip) for a MINIMUM-level VM that lacks slices
and `enumerate`, and 23.5 KB for ordinary CORE-level Python. A port was not
built, `weirdo init --runtime micropython` stays refused for every CH32
selection, and no firmware is offered for hardware testing.

## What would change the answer

1. **Compile on the host.** The device would keep the VM and the `.mpy` loader
   (`MICROPY_PERSISTENT_CODE_LOAD`) without the lexer, parser or compiler. A
   Weirdo host REPL would compile each entry with `mpy-cross` (its source is in
   the managed toolchain) and send the bytecode over CDC. `host-compiled-repl` is
   44956 bytes. With the C console it leaves 16 KB for `machine.Pin`, `time`,
   ADC/PWM and glue. The costs: a new host REPL and an `mpy-cross` host build in
   Weirdo; no on-device `eval`/`exec`; incompatibility with
   mpremote/Thonny raw-REPL tooling; no error messages or line numbers at this
   size; a hand-written USB stack to qualify on hardware. This is the only
   MicroPython design that fits. It is a separate project, not a port of the
   upstream REPL.
2. **A bigger chip.** The on-device floor plus a console and `machine` needs
   about 71 KB at MINIMUM and about 90 KB at CORE level. A WCH part with 128 KB
   or more of flash would hold CORE-level MicroPython with the Rust console.
3. **Vendor compressed extensions.** WCH's GCC can emit the QingKe XW
   instructions, which neither the shipped clang nor rust-lld supports. The
   saving was not measured. Non-WCH GCC was only 882 bytes smaller than clang,
   so XW alone is unlikely to close a 5–7 KB gap.
4. **Forking upstream.** Patching out unconditional core code (`str.format`
   1302, REPL autocomplete, `objstr` methods) would make a fork outside
   Weirdo's pinned-upstream policy. It would need more than 5 KB removed from a
   VM that already lacks most of Python.

Alternatives that keep an on-device interpreter: a smaller Python-like VM
designed for sub-64 KB parts (for example Snek), or another small
language VM. Neither was measured here. The Arduino runtime remains the
supported way to run C++ sketches on this chip.

## Reproduce

```sh
T=$HOME/.weirdo/toolchains/2026.11.02/aarch64-apple-darwin
mkdir -p target/mp/tc && for e in "$T"/*; do ln -sfn "$e" target/mp/tc/; done
ln -sfn "$(dirname "$(dirname "$(find "$HOME/.weirdo/store" -path '*/bin/python3' | head -n 1)")")" target/mp/tc/python
P=docs/internal/development/runtime-probes/ch32-micropython-size
sh $P/measure.sh target/mp/tc target/mp/out     # all VM rows, about 2 minutes
sh $P/console.sh target/mp/tc target/mp/console # Rust and C console rows
```

Full `measure.sh` output for this record:

```text
baseline-os                  flash  84452 (text  70612 rodata  13840 data    0) bss  8648
compress                     flash  83902 (text  70918 rodata  12984 data    0) bss  8648
compress-no-builtin          flash 468836 (text 452936 rodata  15900 data    0) bss  8648
oz                           flash  77648 (text  63808 rodata  13840 data    0) bss  8648
oz-lto                       flash  75642 (text  61830 rodata  13812 data    0) bss  8644
os-error-none                flash  80074 (text  69046 rodata  11028 data    0) bss  8648
os-no-frozen                 flash  83510 (text  70014 rodata  13496 data    0) bss  8648
os-no-import                 flash  82576 (text  69052 rodata  13524 data    0) bss  8648
os-no-sys                    flash  84046 (text  70558 rodata  13488 data    0) bss  8648
os-no-eval-exec              flash  84250 (text  70450 rodata  13800 data    0) bss  8648
os-save-restore              flash  80622 (text  66782 rodata  13840 data    0) bss  8648
repl-smallest                flash  66350 (text  57082 rodata   9268 data    0) bss  8644
frozen-only-smallest         flash  45948 (text  38248 rodata   7700 data    0) bss  8612
repl-no-outliner             flash  67852 (text  58584 rodata   9268 data    0) bss  8644
repl-lto-o1                  flash  66900 (text  57604 rodata   9296 data    0) bss  8648
repl-short-enums             flash  66516 (text  57248 rodata   9268 data    0) bss  8644
repl-no-gc-clear             flash  66392 (text  57124 rodata   9268 data    0) bss  8644
repl-history-1               flash  66328 (text  57060 rodata   9268 data    0) bss  8616
repl-kbd                     flash  66382 (text  57114 rodata   9268 data    0) bss  8660
repl-port-floor              flash  66362 (text  57094 rodata   9268 data    0) bss  8632
repl-port-floor-no-lto       flash  67222 (text  57926 rodata   9296 data    0) bss  8636
host-compiled-repl           flash  44956 (text  37644 rodata   7312 data    0) bss  8628
host-compiled-core           flash  59548 (text  49440 rodata  10108 data    0) bss  8636
level-core                   flash  84646 (text  72390 rodata  12256 data    0) bss  8652
level-basic                  flash  86370 (text  73990 rodata  12380 data    0) bss  8652
level-core-terse             flash  89730 (text  74194 rodata  15536 data    0) bss  8652
```

`console.sh`:

```text
rust-usb-device    flash  16092 static RAM  1856
c-cdc-prototype    flash   2336 static RAM   732
```

## Changes

- The refusal is now one constant, `weird_board_config::ch32::MICROPYTHON_UNAVAILABLE`.
  It is used by board resolution, `weirdo init` and the CH32 foreign build, and
  cites 66362 bytes. `scripts/check-ch32.sh` and the init test check for that figure.
- `docs/src/content/docs/chips/ch32x035/index.mdx`, `docs/src/content/docs/chips/ch32x035/status.mdx` and `docs/src/content/docs/project/roadmap.mdx` cite these measurements.
- The probe copies upstream sources through a symlinked toolchain (it previously
  copied the symlink itself). It resolves its output directory, rebuilds each row
  from clean, accepts `ROWS=`, bundles `save-restore.S` and adds the rows above
  and `console.sh`.

Not done: nothing was executed on hardware. The C CDC prototype and the
host-compiled loader loop in the probe's `main.c` are size stand-ins, not
qualified code.
