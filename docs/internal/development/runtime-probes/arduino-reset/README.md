# Arduino chip reset probe

Run from RAM with a qualified persistent application already installed. It reads
reset flags, prints `ARDUINO_RESET_NEXT`, then calls the public `weird::reset()`
wrapper. Expect verified NOR startup from the installed application. The probe
does not write flash or application files. Never install it persistently: that
would create a deliberate reset loop.
