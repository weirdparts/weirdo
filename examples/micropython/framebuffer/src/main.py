"""Upstream framebuf drawing in a small tile, copied into owned scanout memory."""
import framebuf
import gc
import time
from machine import Timer
from weird import board, display

screen = display.Display(board.displays()[0])
# The port's GC heap is deliberately small. Tiles avoid a full-screen allocation.
width, height = 128, 32
buffer = bytearray(width * height * 2)
canvas = framebuf.FrameBuffer(buffer, width, height, framebuf.RGB565)
redraws = 0

def tick(timer):
    global redraws
    redraws += 1

heartbeat = Timer(-1, period=100, callback=tick)
screen.fill(0x001f)
screen.show()
try:
    for n in range(240):
        canvas.fill(0x001f)
        canvas.text('framebuf', 2, 2, 0xffff)
        canvas.text(str(redraws), 76, 2, 0xffe0)
        canvas.rect(0, 0, width, height, 0xffff)
        canvas.fill_rect(2 + n % (width - 12), 18, 8, 8, 0x07e0)
        if n % 40 == 39:
            canvas.scroll(1, 0)
            gc.collect()
        screen.blit_buffer(canvas, 16, 16, width, height)
        screen.show()
        time.sleep_ms(20)
    print('FRAMEBUF TIMER PASS', redraws)
finally:
    heartbeat.deinit()
    screen.deinit()
