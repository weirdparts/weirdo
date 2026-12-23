# Diretta with MicroPython

Run `weirdo flash` over USB to save this project, replacing the previous
application. D2 blinks three times. Run `weirdo monitor` and press Enter
for a Python prompt. Try `led.on()` and `led.off()`. Ctrl-C interrupts a
loop and Ctrl-D restarts Python. To save your work, edit `src/main.py`
and flash again. The board runs the Python files bundled with the program.
There is no writable filesystem.

This experimental port includes digital inputs and outputs on the
`lights` GPIO bank, USB serial and time. Keep the USB circuit in place.
Press RESET twice within half a second if the program stops responding.
