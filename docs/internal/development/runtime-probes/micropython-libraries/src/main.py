"""Actual micropython-lib defaultdict/operator on display, touch and LittleFS."""
import framebuf
import gc
import os
import time
from defaultdict import defaultdict
from operator import add
from weird import board, display, touch

counts = defaultdict(int)
screen = display.Display(board.displays()[0])
touchscreen = touch.Touch(board.touches()[0])
buffer = bytearray(128 * 32 * 2)
canvas = framebuf.FrameBuffer(buffer, 128, 32, framebuf.RGB565)
reports = 0

def step():
    global reports
    report = touchscreen.read()
    if report is not None:
        reports += 1
        for ident, x, y in report:
            counts[ident] = add(counts[ident], 1)
        canvas.fill(0x001f)
        canvas.text('micropython-lib', 0, 0, 0xffff)
        canvas.text(str(reports), 0, 16, 0xffe0)
        screen.blit_buffer(canvas, 8, 8, 128, 32)
        screen.show()
    return reports

def files():
    path = '/weirdo-library-probe.txt'
    try:
        os.stat(path)
    except OSError as error:
        if error.args[0] != 2:
            raise
    else:
        raise RuntimeError('probe path already exists')
    text = repr(counts.d)
    with open(path, 'w') as f:
        assert f.write(text) == len(text)
    gc.collect()
    with open(path, 'r') as f:
        assert f.read() == text
    os.remove(path)
    print('LIBRARY_FILES_PASS', reports, text)

def close():
    screen.deinit()
    touchscreen.deinit()

if __name__ == '__main__':
    try:
        deadline = time.ticks_add(time.ticks_ms(), 30000)
        print('LIBRARIES_READY: touch the screen')
        while time.ticks_diff(deadline, time.ticks_ms()) > 0:
            step()
            time.sleep_ms(5)
        try:
            os.stat('/lib')
        except OSError:
            print('RAM profile: no mounted filesystem; use persistent profile for files')
        else:
            files()
    finally:
        close()
