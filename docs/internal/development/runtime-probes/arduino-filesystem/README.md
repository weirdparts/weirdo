# Arduino filesystem hardware probe

This Q343 RAM probe mounts the existing MicroPython filesystem through the
Arduino adapter. It never formats or replaces firmware. It verifies both saved
validation files, writes and reads 10 KiB across erase blocks, tests shared file
cursors, directory iteration, remount and handle invalidation, and removes its
scratch directory. It leaves `/weird-arduino-fs-validation.txt` containing
`Arduino LittleFS persistence\n`, then requests a whole-chip reset into installed
MicroPython. Existing scratch or output paths cause refusal before writes.

Build with `weirdo build` in this directory. Close monitors and remove recovery
SD. Hold BOOT, tap RESET, hold BOOT two seconds, release, then upload with
`weirdo --port PORT run --initiate`. Capture `ARDUINO_FS_PASS` and normal NOR boot.
The test writes only within the configured filesystem partition.

After returning to MicroPython, use `weirdo fs get` from the MicroPython project
to verify the output file, then remove it with `weirdo fs rm`. Run the saved-file
and REPL checker with `--storage-verify --resume-demo`. No persistent boot code
changes in this test. Record the exact built image hash and hardware results
in the validation record before promoting hardware support.
