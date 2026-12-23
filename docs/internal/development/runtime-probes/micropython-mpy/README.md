# Portable .mpy compatibility acceptance

This internal fixture checks compiled packages against the actual running VM.
No Arduino packaging or native project migration is involved.

Prerequisites:

- Run `scripts/check-micropython-devices.sh` to build the pinned native mpy-cross.
- Build the release Weirdo executable and install updated MicroPython firmware
  with persistent bytecode loading and `/lib` in its default import path.
- Keep the existing filesystem mounted; never format it for this test.
- The device's managed package set must be empty. The earlier managed `boot.py`
  compatibility file can remain. Close other serial monitors.

From the repository root:

```sh
sh docs/internal/development/runtime-probes/micropython-mpy/prepare.sh
WEIRDO_TEST_PORT=/dev/cu.usbserial-110 cargo test -p weirdo --bin weirdo \
  deploy::tests::hardware_mpy_compatibility -- --ignored --nocapture
```

The preparation script generates two `.mpy`-only packages and complete locked
projects under ignored `target/mpy-compatibility`. Source files stay outside the
library directory. The test invokes the public CLI for both deployments and
checks nested relative imports, classes, closures, comprehensions, generators,
exceptions, GC and repeated raw soft resets. It mutates each header field in the
host fixture in turn, verifies deployment refuses incompatible files, and
compares the device manifest and installed bytes before/after every refusal.
Host fixture bytes are restored after each command.

If the test stops after installing its own probe, set `WEIRDO_MPY_RESUME=1`
when rerunning it. Resume permits only this probe's two managed bytecode files
and the earlier managed bootstrap; other managed package sets are still refused.

The test preserves the existing saved-file contents, requests a demo restart,
and leaves version 2 installed for a physical cold-boot check. Unplug USB-C at
the board for ten seconds and reconnect without BOOT or a recovery SD. After
confirming USB removal/reconnection and normal startup, run:

```sh
WEIRDO_TEST_PORT=/dev/cu.usbserial-110 cargo test -p weirdo --bin weirdo \
  deploy::tests::hardware_mpy_after_power_cycle -- --ignored --nocapture
```

The power-cycle test does not establish that power was removed: record the
physical action and boot capture separately. It verifies the stored bytecode
still imports after reconnecting and soft-resetting the VM.

Remove the managed probe when finished:

```sh
cd target/mpy-compatibility/v2
../../../target/release/weirdo --env empty --port /dev/cu.usbserial-110 deploy --offline
```

Run the ordinary REPL/storage acceptance and the physical BOOT recovery check
for the final installed firmware. These ignored hardware tests do not run in
CI and do not themselves flash firmware. On failure, they may leave Python at
the REPL; recover any unfinished deployment before restarting the application.

Scope: portable bytecode, `.mpy` format 6, maximum 31-bit small integers. Native
and Viper modules remain unsupported. Minimal builds may omit `__file__`; the
test instead verifies no `.py` fallback exists in the installed package.
