# Peripheral API boundary audit

This extends the [device-object change](device-objects-2026-10-29.md) through
the existing HAL, C ABI, runtime adapters, board configuration and project build
path. It does not add bindings for peripherals that a foreign runtime does not
yet implement.

## Audit and changes

| Capability | Ownership and API | Result |
| --- | --- | --- |
| GPIO | Rust `Input`/`Output` own pads. C operations require a GPIO handle. | Already explicit; moved the C operations and D121 adapter into dedicated modules. |
| UART | Rust `Uart<N>` owns its instance and pads; implements embedded I/O. | Already explicit. The foreign console remains the board-configured runtime stream with one exclusive handle. General foreign UART selection is not implemented. |
| I2C and SPI | Rust controller instances own their pads; portable drivers use embedded HAL traits. | Already explicit; no new foreign bus bindings. Touch retains its I2C owner. |
| PSRAM and storage | Rust initialization and region owners control memory; scanout retains both buffers. SPI NOR consumes an explicit bus/device. | Already explicit; no implicit heap or globally writable framebuffer added. |
| Display | Independently registered scanout owner and foreign handles. | Dedicated Rust adapter and C operations module, independent `display` feature and startup, Arduino `weird/Display.h`, existing Python device methods. |
| Touch | Independently registered controller, bus and control-pad owners. | Dedicated Rust adapter and C operations module, independent `touch` feature and startup, Arduino `weird/Touch.h`, existing Python device methods. |
| Timing | Rust hardware delay and Embassy time; MicroPython upstream `time`. | C timing operations separated; Arduino helpers moved into `weird/Time.h` under `weird::time`. |
| Board discovery | Explicit resource selection, no peripheral operations. | MicroPython `weird.board` returns device objects; board configuration supplies independent touch bounds. |

`Weird.h` is an optional include-only umbrella. The examples include specific
headers. The C ABI remains revision 3; signatures, layouts and handle semantics
are unchanged by this follow-up. Shared handle bookkeeping retains the existing
foreground borrow guard and stale/wrong-kind checks.

The former `display-touch` feature is removed. Both public projects and the
performance probe now request `display` and `touch`. Weirdo validates these
individually. A display-only build does not initialize touch or include GT911;
a touch-only build does not initialize scanout or depend on embedded graphics.
Selecting neither leaves the runtime console available. Disabling a capability
returns an empty device enumeration and rejects opening it.

Touch bounds can be specified with `[touch].width` and `[touch].height`.
Both must be nonzero and supplied together. Omitting both inherits configured
panel dimensions for existing boards. A touch-only board must specify its
bounds explicitly. Generated touch code uses its own `WIDTH`/`HEIGHT`, rather
than reaching into the display module. The Q343's resolved bounds remain
480 by 272. Its combined startup retains touch reset before scanout and enables
the backlight after both selected controllers are ready.

## Acceptance

The following software checks passed on macOS ARM64:

- `scripts/check.sh`, including Rust/Embassy, custom boards, standalone
  projects, chip variants and graphics regression checks.
- `scripts/check-ffi.sh`, including generated header agreement, C/C++
  conformance, each capability combination with Clippy warnings denied,
  unrelated-driver dependency exclusions and required recovery refusal.
- `scripts/check-foreign-runtimes.sh`, including runtime links and the final
  linked PSRAM instruction audit.
- `scripts/check-foreign-projects.sh`, including relocated Arduino and
  MicroPython RAM/NOR builds with the bundled SDK and partition refusals.
- `scripts/check-micropython-devices.sh`, executing the native device module
  in upstream MicroPython with GC, identity, independent devices, deinit and
  reset invalidation checks.
- `scripts/check-multitouch-examples.sh`, comparing actual example frames with
  independent full redraws.
- Formatting and `git diff --check`.

The board/configuration tests cover missing, partial and zero touch bounds,
touch-only generation, and project selections for neither, either or both
capabilities. This is software acceptance; no hardware has been programmed
by this follow-up. The ABI 2 image described
in the [persistent console record](micropython-console-persistent-2026-10-28.md)
remains installed; neither this record nor the prior ABI 3 build record claims
hardware qualification of the new source.

| Board/part and boot mode | Rust | Embassy | Arduino | MicroPython | Weirdo/templates | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Q343/D121BAV SRAM and staged NOR | Existing owned APIs retained; checks passed | Existing owned APIs retained; checks passed | Specific device headers and timing namespace; build/host checks passed | Existing device API retained; build/VM tests passed | Independent feature validation and relocated project builds passed | Early BOOT hook unchanged; exact-image hardware qualification pending |
| D121BAV independent capabilities | None/display/touch/both startup combinations cross-checked with Clippy | Not applicable to foreign runner | Shared bootstrap build-only | Shared bootstrap build-only | Unsupported profiles still rejected | Direct persistent second-stage configurations rejected |
| D121BBV ABI proof | C/C++ cross-build only | Not applicable | Link-only | No qualified VM board | Existing configuration checks | No physical BBV acceptance |
| Touch-only custom board | Explicit bounds generation tested | Uses same board generator | Foreign custom profiles unavailable | Foreign custom profiles unavailable | Missing/partial/zero bounds rejected | Existing recovery validation retained |

## Final bundled builds

The installed Weirdo was refreshed after the changes. Both final public projects
built successfully with its bundled SDK, digest
`17c1b8d0297849f5c8ab4a9dce7389dae6ce1fceb5a90aa77309f1b8b1cc0c06`.
These final builds retain the combined startup ordering described above.

| `q343-flash` artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| MicroPython `application.wapp` | 126240 | `30eb2adf19104b163a02bac4e2cd70e53d25d2cf7ad98515bd30919ed8455fa2` |
| MicroPython `d121bav-nor-loader.aic` | 14096 | `53e6698c6a62cf31e9e6642527e237973ffcb04162fae0debeec01fc0d985389` |
| Arduino `application.wapp` | 34968 | `34ea8cce838025220df4d2b2f9b8ebc767bcbfb979abfe9cd431614846cbd199` |
| Arduino `d121bav-nor-loader.aic` | 13840 | `82d24397cde1059ac6fefdca86518f31a0a8835e4413be206c23f2320a048b60` |

These replace the prior ABI 3 build artifacts, not the firmware installed on
the physical board. Cold boot, device-object REPL checks, visual multitouch and
early BOOT recovery remain pending on these exact images.
