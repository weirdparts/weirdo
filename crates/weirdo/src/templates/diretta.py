from machine import Pin
import time

led = Pin(18, Pin.OUT)
for i in range(3):
    led.on()
    time.sleep_ms(250)
    led.off()
    time.sleep_ms(250)
