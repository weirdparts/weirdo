# Diretta with Arduino

Connect Diretta over USB. Run `weirdo flash` to save the sketch, replacing
the previous application. D2 blinks and Serial echoes the bytes you send.
Edit `src/main.cpp` and flash again. The USB loader stays installed.
If the sketch stops responding, press RESET twice within half a second.

This experimental core supports digital INPUT and OUTPUT, timing and USB
Serial. `LED_BUILTIN` is IO18. Add up to seven more GPIO pins to the
`lights` circuit in `weird.toml`, for example `pins = { p0 = "IO18", p1 = "IO7" }`.
Then use `pinMode(7, OUTPUT)` to drive IO7. Keep the USB circuit in place.
Pull resistors, analog I/O, peripheral buses and pin interrupts aren't exposed.
