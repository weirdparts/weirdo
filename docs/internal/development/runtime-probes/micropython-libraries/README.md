# MicroPython library qualification

`weird.lock` pins actual micropython-lib defaultdict and operator sources.
The probe counts GT911 contact reports with these libraries, draws counts through
upstream framebuf, and round-trips the counts through a LittleFS file. It refuses
to replace an existing `/weirdo-library-probe.txt`.

Run `weirdo sync` and `weirdo build` for the RAM profile. The complete application
collects reports for 30 seconds. RAM has no mounted filesystem; its file check
requires the persistent profile or deployment to installed firmware with storage.

For an installed MicroPython image with framebuf, run this test from the repo:

```sh
WEIRDO_TEST_PORT=PORT WEIRDO_TRACE_DEPLOY=1 \
  cargo test --locked -p weirdo hardware_upstream_libraries -- --ignored --nocapture
```

It deploys the pinned libraries alongside the original package set, refuses name
collisions and requests 30 seconds of touch after staging finishes. The displayed
count stops at the end of that interval while the host verifies and restores
files. It calls `files()` for the storage roundtrip and `close()` before restoring
the original packages and restarting the usual application. A failed test leaves
its evidence in place for inspection; do not blindly remove existing packages.
