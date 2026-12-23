# D121 foreign runtime bootstrap

This crate holds the shared Rust startup and board-owned peripherals for the
experimental Arduino and MicroPython projects. Weirdo builds this static
archive with the resolved board configuration, then links the selected
application against it.

The selected part sets the PSRAM capacity. Display and touch are optional. The
configured application console is independent of the UART0 download transport.
Startup and fatal diagnostics use that console only after startup initializes
it. They do not assume the loader left the UART configured.

The selected first stage, RAM or NOR, initializes PSRAM and validates the
application before handoff. This runtime adopts the remaining memory without
retraining it. The `display` feature installs scanout and both framebuffer
owners. The independent `touch` feature installs the GT911 bus and control
pads, with the touch bounds from the board configuration. Enabling one does not
initialize the other.

This second stage rejects direct persistent startup. Persistent projects use
the separate NOR first stage, which runs the required early BOOT recovery.

`ui-benchmark` is an internal measurement feature. Normal project builds omit it.
The development FFI conformance project compiles this same source through its
own manifest to test C/C++ linking and host error contracts.
