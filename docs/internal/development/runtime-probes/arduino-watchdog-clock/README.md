# D121 watchdog clock probe

Run only from RAM with qualified persistent firmware installed. The probe uses
the public Arduino watchdog owner, reads the documented counter and thresholds,
and compares six 500 ms samples against the monotonic timer. It checks the
60000 ms maximum threshold, feeding beyond the 2000 ms expiry interval, then
deliberately stops feeding. Expect installed firmware to boot after expiry.

The accepted counter ratio is 32000 ticks per nominal second within 0.5 percent.
The counters share an oscillator, so this does not measure absolute clock
accuracy. No flash or saved files are written. Never install this probe in NOR.
