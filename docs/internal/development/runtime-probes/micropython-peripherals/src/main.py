"""Q343-only RAM probe using documented onboard GT911 and backlight wiring."""
from machine import Pin, I2C, ADC, PWM
import time

# Match the shared board adapter's GT911 reset/address selection sequence.
reset = Pin("PD23", Pin.OUT, value=0)
time.sleep_ms(10)
interrupt = Pin("PD22", Pin.OUT, value=0)
time.sleep_ms(2)
reset.on()
time.sleep_ms(5)
reset.deinit()
reset = Pin("PD23", Pin.IN, Pin.PULL_UP)
time.sleep_ms(50)
interrupt.deinit()
interrupt = Pin("PD22", Pin.IN, Pin.PULL_UP)
bus = I2C(1, scl="PA2", sda="PA3")
assert 0x5d in bus.scan()
assert bus.writeto(0x5d, b"") == 0
identity = bus.readfrom_mem(0x5d, 0x8140, 4, addrsize=16)
assert identity[:3] == b"911"
for hz in (100000, 400000):
    bus.init(freq=hz)
    for _ in range(20):
        bus.writeto(0x5d, b"\x81\x40", stop=False)
        assert bus.readfrom(0x5d, 4) == identity
    bus.writeto(0x5d, b"\x81\x40", stop=False)
    bus.cancel()
    assert bus.readfrom_mem(0x5d, 0x8140, 4, addrsize=16) == identity
    print("I2C_PASS", hz)

# PA4 is not a configured board resource. This only establishes that a bounded
# conversion completes and returns a 16-bit result; it does not test accuracy.
adc = ADC("PA4")
samples = [adc.read_u16() for _ in range(8)]
assert all(0 <= sample <= 65535 for sample in samples)
adc.deinit()
print("ADC_CONVERSION_PASS", samples)

# PE12 is the verified onboard backlight, PWM1 B. Display/touch adapters are
# disabled in this probe so they cannot own these pins concurrently.
backlight = PWM("PE12", freq=1000, duty_u16=0)
print("BACKLIGHT_TEST: dim/bright twice; visual brightness only, no frequency measurement")
for hz in (1000, 2000):
    backlight.freq(hz)
    for duty in (0, 8192, 65535):
        backlight.duty_u16(duty)
        time.sleep_ms(600)
    assert backlight.freq() == hz
backlight.deinit()
print("PWM_CONFIGURATION_PASS")

events = 0
def edge(pin):
    global events
    events += 1

irq = interrupt.irq(edge, trigger=Pin.IRQ_RISING | Pin.IRQ_FALLING)
print("TOUCH_IRQ_READY: touch and release the glass; screen image is not used")
reports = 0
released = False
start = time.ticks_ms()
while time.ticks_diff(time.ticks_ms(), start) < 180000:
    status = bus.readfrom_mem(0x5d, 0x814e, 1, addrsize=16)[0]
    if status & 0x80:
        count = status & 15
        assert count <= 5
        if count:
            reports += 1
        elif reports:
            released = True
        bus.writeto_mem(0x5d, 0x814e, b"\0", addrsize=16)
    if reports and released and events:
        break
    time.sleep_ms(10)
irq.trigger(0)
assert reports and released and events, "no complete touch/IRQ sequence before timeout"
print("GPIO_IRQ_PASS", events, reports)
interrupt.deinit()
reset.deinit()
bus.deinit()
print("PERIPHERAL_PROBE_PASS")
