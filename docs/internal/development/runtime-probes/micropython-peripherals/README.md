# Q343 peripheral acceptance

This unpublished project runs in RAM with the display/touch adapters disabled.
It uses the verified board wiring directly to test the new MicroPython adapters.
It never opens the filesystem or programs flash.

```sh
weirdo build
# Enter BOOT/RESET with no recovery SD card.
weirdo --port /dev/cu.usbserial-110 run
```

The probe resets the GT911 at address 0x5d, scans and probes it, then checks its
identity with combined and separate repeated-start reads at 100/400 kHz. It
reads PA4 as an ADC input and changes PWM frequency/duty on the PE12 backlight.
Touch and release the glass when `TOUCH_IRQ_READY` appears. The program checks
that contact reports, a release and deferred GPIO callbacks all occurred.

`ADC_CONVERSION_PASS` only establishes completion and range. The input has no
known reference voltage. `PWM_CONFIGURATION_PASS` checks register configuration
and getters; observed backlight changes establish output activity, not measured
frequency/duty accuracy. The screen is not initialized for rendering here.
SPI1 electrical behavior remains untested because no external wiring is present.

After this probe, RESET returns to the installed application. To load another
RAM probe or program the final firmware, use the usual BOOT/RESET sequence.
