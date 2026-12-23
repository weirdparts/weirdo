# MicroPython package deployment acceptance

This project is an internal fixture for the native `weirdo deploy` command.
It does not need a toolchain to deploy. The board must already run MicroPython
with a mounted writable filesystem. Close other monitors. Do not enter BOOT mode.

From this directory, using the repository's newly built Weirdo:

```sh
weirdo lock --offline
weirdo --port /dev/cu.usbserial-110 deploy --offline
```

At the friendly REPL, interrupt the application and check:

```python
import weirdo_deploy_probe
assert weirdo_deploy_probe.VALUE == 42
```

Change the local `VALUE`, deploy again, and verify the new value after soft reset.
Restore the fixture source before finishing. Remove the managed probe with:

```sh
weirdo --env empty --port /dev/cu.usbserial-110 deploy --offline
```

There is one managed package set per device. Do not run this fixture over a
user's existing managed deployment without arranging to restore that package
set. The host hardware test refuses a pre-existing package manifest and user
`boot.py`. Both hardware tests are ignored by default:

```sh
WEIRDO_TEST_PORT=/dev/cu.usbserial-110 cargo test -p weirdo --bin weirdo \
  deploy::tests::hardware_packages -- --ignored --nocapture
# After deploying this fixture with VALUE=42:
WEIRDO_TEST_PORT=/dev/cu.usbserial-110 cargo test -p weirdo --bin weirdo \
  deploy::tests::hardware_friendly_boot_import -- --ignored --nocapture
```

Run these Cargo commands from the repository root. The first test installs,
imports, updates and removes a probe, checks soft-reset persistence, and compares
existing saved-file bytes. It leaves an empty package manifest and, on old
firmware, the managed `/boot.py` import-path bootstrap. The second verifies the
CLI-installed package imports through the actual friendly-startup path. Both
request a demo restart on success; a failed test may leave the REPL interrupted.

Host tests inject a lost connection at every filesystem mutation in update and
rollback, and check conflicts, corrupt backups, path rejection, incompatible
bytecode and raw-paste framing. `check-micropython-devices.sh` compiles portable
`.mpy` with upstream mpy-cross and imports it in the native VM. The target runtime
and project checks compile the real D121 VM with bytecode loading and `/lib`
precedence; these builds do not prove hardware execution of new firmware.
