# Internal timing probe. Prints outside timed intervals, then runs the actual demo.
import gc
import time
from weird import display as displays, touch as touches
display = displays.Display(0)
touch = touches.Touch(0)

assert time.ticks_diff(time.ticks_add(0, -1), 0) == -1
start = time.ticks_us()
time.sleep_ms(2)
assert time.ticks_diff(time.ticks_us(), start) >= 2000
time.sleep_us(2)
assert isinstance(time.ticks_cpu(), int)
print("TIME API OK")

width, height = display.size()
gc.collect()
start = time.ticks_us()
display.fill_rect(0, 0, width, height, 0x001f)
print("PERF clear_us", time.ticks_diff(time.ticks_us(), start))

for fingers in (1, 5):
    gc.collect()
    start = time.ticks_us()
    for sample in range(32):
        for finger in range(fingers):
            x = 32 + finger * 60
            display.fill_rect(x, 32, 25, 25, 0xffe0)
            display.fill_rect(x, 32, 25, 25, 0x001f)
    print("PERF draw_us fingers", fingers, "samples", 32,
          "total", time.ticks_diff(time.ticks_us(), start))

start = time.ticks_us()
for sample in range(32):
    touch.read()
print("PERF poll_us samples", 32, "total", time.ticks_diff(time.ticks_us(), start))
start = time.ticks_us()
for sample in range(32):
    display.show()
print("PERF present_us samples", 32, "total", time.ticks_diff(time.ticks_us(), start))
gc.collect()
print("PERF DONE; starting multitouch demo")
import demo
