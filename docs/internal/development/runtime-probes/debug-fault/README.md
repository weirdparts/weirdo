# Symbolication hardware probe

Build this RAM-only Arduino project, then enter BOOT/RESET and run:

```sh
weirdo --port PORT run --elf target/weirdo/q343/application.elf
```

The program intentionally traps after printing its marker. The serial trap PC
must resolve to `fault_site` in `src/main.cpp`. Reset normally afterward to return
to the installed application. No flash writes are part of this probe.
