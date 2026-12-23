"""Run the actual example with a host display model, not an embedded VM test."""
import runpy
import sys
import types
from pathlib import Path

WIDTH, HEIGHT = 480, 272
BLUE = 0x001F
COLORS = [0xFFE0, 0x07FF, 0xF81F, 0x07E0, 0xF800]
buffers = [[0xA55A] * (WIDTH * HEIGHT), [0x5AA5] * (WIDTH * HEIGHT)]
back = presents = painted = 0
current = ()
reports = []
for frame in range(100):
    contacts = []
    for i in range(frame % 6):
        tracking_id = (frame + i) % 5
        x = (479 if i % 2 else 0) if frame % 3 == 0 else 230 + tracking_id * 5
        y = (0 if i % 2 else 271) if frame % 3 == 0 else 126 + tracking_id * 5
        contacts.append((tracking_id, x, y))
    reports.extend([tuple(contacts), None])
reports = iter(reports)


def fill(frame, x, y, w, h, color):
    for row in range(max(0, y), min(HEIGHT, y + h)):
        for col in range(max(0, x), min(WIDTH, x + w)):
            frame[row * WIDTH + col] = color


def fill_rect(x, y, w, h, color):
    global painted
    painted += w * h
    fill(buffers[back], x, y, w, h, color)


def present():
    global back, presents, painted
    expected = [BLUE] * (WIDTH * HEIGHT)
    if presents >= 2:
        assert current is not None
        assert painted <= 10 * 25 * 25
        for tracking_id, x, y in current:
            fill(expected, x - 12, y - 12, 25, 25, COLORS[tracking_id % 5])
    assert buffers[back] == expected, f"frame {presents} differs from full redraw"
    back ^= 1
    presents += 1
    painted = 0


class Finished(Exception):
    pass


def touch():
    global current
    try:
        current = next(reports)
        return current
    except StopIteration:
        raise Finished from None


module = types.ModuleType("weird")
display = types.SimpleNamespace(
    size=lambda: (WIDTH, HEIGHT),
    fill=lambda color: fill_rect(0, 0, WIDTH, HEIGHT, color),
    fill_rect=fill_rect, show=present,
)
module.display = types.SimpleNamespace(Display=lambda index: display)
module.touch = types.SimpleNamespace(Touch=lambda index: types.SimpleNamespace(read=touch))
sys.modules["weird"] = module
sys.modules["time"] = types.SimpleNamespace(sleep_ms=lambda ms: None)
root = Path(__file__).resolve().parents[4]
try:
    runpy.run_path(str(root / "examples/micropython/multitouch/src/main.py"))
except Finished:
    pass
assert presents == 102
print("PASS: Python frames match full redraw; updates paint at most 6250 pixels")
