# Diretta with Embassy

Connect Diretta over USB and run `weirdo flash`. This saves the program
in place of your previous application. This starter runs from flash.
The USB loader stays installed.

D2 blinks while the other task echoes bytes over USB. Open the serial
monitor to try it. Edit `src/main.rs` to change the timing. Keep the USB
circuit and the 20 MHz clock. Embassy uses the machine timer and TIMER1
(countdowns 2 and 3). Call `board::init()` before using timers.

If the app stops responding, press RESET twice within half a second.
