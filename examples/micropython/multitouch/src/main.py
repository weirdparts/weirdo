from weird import display as displays, touch as touches
import time

display = displays.Display(0)
touch = touches.Touch(0)
width, height = display.size()
blue = 0x001f
colors = [0xffe0, 0x07ff, 0xf81f, 0x07e0, 0xf800]

previous = [(), ()]
back = 0
for _ in range(2):
    # Initialize both physical buffers before tracking their old markers.
    display.fill(blue)
    display.show()

while True:
    contacts = touch.read()
    if contacts is None:
        # No fresh report. This is different from an empty release report.
        time.sleep_ms(10)
        continue

    # Erase every old marker in this buffer before drawing any new ones.
    for tracking_id, x, y in previous[back]:
        display.fill_rect(x - 12, y - 12, 25, 25, blue)
    for tracking_id, x, y in contacts:
        display.fill_rect(x - 12, y - 12, 25, 25, colors[tracking_id % 5])
    display.show()
    # Advance history only after the old front buffer is safe to draw into.
    previous[back] = contacts
    back ^= 1
