# Arduino files

This sketch appends a line to `/arduino-example.txt`, prints the file and lists
the root directory, using `File`, `Print` and LittleFS. The filesystem must
already exist. The sketch never formats storage. It uses the same filesystem
partition as the MicroPython Q343 examples, so their saved files stay
available.

```sh
weirdo sync
weirdo build
weirdo --port /dev/cu.usbserial-110 run --initiate
```

Close any serial monitor and remove the recovery SD card. To enter the ROM
loader, hold BOOT, tap RESET, keep BOOT held for two seconds, then release it.
The default profile runs in RAM and leaves installed firmware unchanged. The
sketch still appends to its log in flash. Tap RESET without BOOT to return to
the installed firmware. Replace the port name with your own.

To install the sketch in flash, use `weirdo --env q343-flash flash`. This
replaces the application and its recovery loader and keeps the filesystem.
The partition layout in `weird.toml` must match the installed filesystem.

`LittleFSFS files;` declares an explicit owner. Only one object can mount this
partition at a time. `files.begin()` returns false and leaves an unknown or
damaged volume untouched. `files.format()` is a separate call that destroys
every file, and it works only while the partition is unmounted. Call it only
when you mean to replace all files.

See the [Arduino API](../../../docs/reference/arduino.md) for
supported modes, ownership and error handling.

## Status

The adapter passes host tests and a Q343 RAM hardware probe, including
MicroPython reading an Arduino-written file after reset. This persistent example
has build coverage only.
