"""RAM-only watchdog feed/expiry probe. Installed application starts on expiry."""
from machine import WDT, reset_flags
import time
print('WDT_FLAGS_BEFORE', reset_flags())
w = WDT(0, timeout=2000)
for n in range(8):
    time.sleep_ms(500)
    w.feed()
    print('WDT_FEED', n)
print('WDT_EXPIRE_NEXT')
while True:
    time.sleep_ms(100)
