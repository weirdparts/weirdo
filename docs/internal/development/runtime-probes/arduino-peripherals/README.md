# Q343 Arduino peripheral acceptance

This unpublished RAM project uses the onboard GT911 and backlight with the
normal display/touch adapters disabled. Run `weirdo build`, enter BOOT/RESET
with recovery SD removed, then `weirdo --port <port> run`.

It exercises native `TwoWire` empty probes and repeated-start reads at 100/400
kHz, `analogRead`, `analogWrite`, and `attachInterrupt`/`detachInterrupt` with
real touch activity. Touch, move and release when `TOUCH_IRQ_READY` appears.
RESET returns to the installed firmware. The probe never accesses the filesystem.

ADC completion is not calibration. PWM configuration and optional observed
backlight activity do not establish waveform accuracy. The display is not
initialized. SPI electrical testing still requires verified external wiring.
