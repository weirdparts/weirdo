"""Real MicroPython objects over the Rust host ABI fixture, with two devices."""
import gc
import weird
import _weird_fixture as fixture
from weird import board, display, touch


def raises(kind, fn, *args, **kwargs):
    try:
        fn(*args, **kwargs)
    except kind:
        return
    raise AssertionError("expected exception")


fixture.install()
assert not hasattr(weird, "fill_rect")
assert not hasattr(weird, "sleep_ms")
assert not hasattr(board, "display")
assert board.displays() == (0, 1)
assert board.touches() == (0, 1)
first, second = display.Display(0), display.Display(1)
t, other_touch = touch.Touch(0), touch.Touch(1)
# Enumeration does not acquire devices or change their owners.
assert board.displays() == (0, 1)
raises(RuntimeError, display.Display, 0)
raises(RuntimeError, touch.Touch, 1)
raises(TypeError, display.Display)
assert first.size() == (4, 4) and second.size() == (8, 4)
assert second.width() == 8 and second.height() == 4
first.fill(0xf800)
second.fill_rect(-2, -2, 4, 4, 0x07e0)
first.show()
second.show()
import framebuf
storage = bytearray(32 * 16 * 2)
frame = framebuf.FrameBuffer(storage, 32, 16, framebuf.RGB565)
frame.fill(0)
frame.rect(0, 0, 16, 16, 0xf800)
frame.line(0, 0, 7, 7, 0x07e0)
assert frame.pixel(7, 7) == 0x07e0
frame.text('Hi', 0, 0, 0xffff)
assert any(storage)
frame.pixel(3, 3, 0x1234)
frame.scroll(1, 2)
assert frame.pixel(4, 5) == 0x1234
del storage
gc.collect()  # Upstream FrameBuffer retains its backing bytearray.
first.blit_buffer(frame, -1, -1, 32, 16)
first.show()
for x in range(20):
    frame.fill(0)
    frame.fill_rect(x, 4, 4, 4, 0x07e0)
    first.blit_buffer(frame, 0, 0, 32, 16)
    first.show()
raises(ValueError, first.blit_buffer, b'\x00', 0, 0, 1, 1)
raises(ValueError, first.blit_buffer, frame, 0, 0, 32, 16, 31)
raises(ValueError, first.blit_buffer, frame, 0, 0, -1, 16)
print('PASS: upstream framebuf drawing, text, scrolling, animation and rooted buffers')
assert t.read() == ((0, 1, 2),)
assert other_touch.read() == ((1, 2, 2),)
assert t.read() is None
assert t.read() == ()
raises(ValueError, display.Display, -1)
raises(ValueError, display.Display, 2)
raises(ValueError, touch.Touch, 2)
raises(ValueError, first.fill, 0x10000)
raises(ValueError, first.fill_rect, 0, 0, -1, 1, 0)
raises(TypeError, type(first).fill, 42, 0)
raises(TypeError, type(first).show, t)
raises(TypeError, type(t).read, first)
raises(TypeError, type(first).deinit, 42)

first.deinit()
first.deinit()
raises(ValueError, first.show)
reopened = display.Display(0)
assert reopened is not first
assert reopened.size() == (4, 4)
assert second.size() == (8, 4)
# Unreachable owners release their claims through GC finalisers.
del reopened
gc.collect()
for _ in range(100):
    current = display.Display(0)
    assert current.size() == (4, 4)
    del current
    gc.collect()
t.deinit()
raises(ValueError, t.read)
new_touch = touch.Touch(0)
assert second.size() == (8, 4)
# Reset invalidates handles even if this host test retains old Python objects.
fixture.reset()
raises(RuntimeError, second.show)
raises(RuntimeError, other_touch.read)
new_second = display.Display(1)
# Finalizing an old owner cannot close a new generation's handle.
del second
gc.collect()
assert new_second.size() == (8, 4)
assert board.touches() == (0, 1)
print("PASS: explicit owners, discovery, isolation, types, GC, deinit and reset revocation")

from machine import Pin
p = Pin("PA2", Pin.OUT, value=1)
assert p.value() == 1 and p() == 1
p.off()
assert p() == 0
p(True)
assert p() == 1
p.value(0)
assert p() == 0
raises(RuntimeError, Pin, 2, Pin.OUT)
raises(ValueError, Pin, "PA32")
raises(ValueError, Pin, "PA2", 99)
raises(ValueError, Pin, 3, Pin.OUT, Pin.PULL_UP)
p.deinit()
p.deinit()
raises(ValueError, p.value)
p = Pin(2, Pin.IN, Pin.PULL_UP)
raises(RuntimeError, p.on)
p.deinit()
for _ in range(40):
    p = Pin(2, Pin.OUT)
    del p
    gc.collect()
# Console pads cannot be claimed through the GPIO adapter.
raises(RuntimeError, Pin, 0, Pin.OUT)
print("PASS: machine.Pin ownership, modes, values, reserved pins and GC")

from machine import UART
u = UART(1, 115200, tx="PA2", rx="PA3")
raises(RuntimeError, UART, 1, 115200, tx=2, rx=3)
assert u.read(1) is None and u.any() == 0
assert u.write(b"hello world") == 8
assert not u.txdone()
assert u.any() == 1 and u.any() == 1
assert u.read(8) == b"hello wo"
assert u.txdone()
assert u.write(b"test") == 4
buf = bytearray(8)
assert u.readinto(buf) == 4 and buf[:4] == b"test"
u.deinit()
raises(ValueError, u.read, 1)
for _ in range(40):
    u = UART(1, tx=2, rx=3)
    del u
    gc.collect()
raises(RuntimeError, UART, 0, tx=0, rx=1)
print("PASS: UART isolation, partial transfers, stream protocol, deinit and GC")

from machine import I2C
bus = I2C(0, scl="PA8", sda="PA9")
raises(RuntimeError, Pin, 8, Pin.OUT)
raises(RuntimeError, I2C, 0, scl=8, sda=9)
raises(RuntimeError, I2C, 1, scl=2, sda=3)
raises(ValueError, I2C, 0, scl=8, sda=9, freq=1000000)
assert bus.writeto(0x50, b"abc") == 3
assert bus.readfrom(0x50, 3) == b"\x00\x01\x02"
assert bus.readfrom_mem(0x50, 0x20, 3) == b"\x20\x21\x22"
assert bus.readfrom_mem(0x50, 0x1234, 2, addrsize=16) == b"\x12\x13"
buf = bytearray(2)
bus.readfrom_mem_into(0x50, 0x40, buf)
assert buf == b"\x40\x41"
bus.writeto_mem(0x50, 0x20, b"abc")
raises(OSError, bus.readfrom, 0x51, 1)
raises(ValueError, bus.readfrom, 0x50, 0)
raises(ValueError, bus.writeto, 0x50, b"", False)
bus.deinit()
raises(ValueError, bus.readfrom, 0x50, 1)
for _ in range(40):
    bus = I2C(0, scl=8, sda=9, freq=400000)
    del bus
    gc.collect()
print("PASS: I2C ownership, buffers, repeated-start memory reads, errors and GC")

from machine import SoftSPI
for polarity in (0, 1):
    for phase in (0, 1):
        for firstbit in (SoftSPI.MSB, SoftSPI.LSB):
            spi = SoftSPI(sck=10, mosi=11, miso=12, polarity=polarity, phase=phase, firstbit=firstbit)
            raises(RuntimeError, Pin, 10, Pin.OUT)
            assert spi.read(3, 0xa5) == b"\xa5\xa5\xa5"
            buf = bytearray(b"abc")
            spi.write_readinto(buf, buf)
            assert buf == b"abc"
            spi.readinto(buf, 0x5a)
            assert buf == b"ZZZ"
            spi.write(b"test")
            raises(ValueError, spi.write_readinto, b"a", buf)
            spi.deinit()
            raises(ValueError, spi.write, b"a")
spi = SoftSPI(sck=10, mosi=11, miso=12)
del spi
gc.collect()
spi = SoftSPI(sck=10, mosi=11, miso=12)
spi.deinit()
print("PASS: SoftSPI buffers, all configurations, ownership and GC")

from machine import SPI, ADC, PWM
for mode in range(4):
    spi = SPI(1, sck=10, mosi=11, miso=12, polarity=mode >> 1, phase=mode & 1)
    raises(RuntimeError, SoftSPI, sck=10, mosi=11, miso=12)
    buf = bytearray(b"abc" * 300)
    spi.write_readinto(buf, buf)
    assert buf == b"abc" * 300
    spi.init(baudrate=100000, firstbit=SPI.LSB)
    spi.readinto(buf, 0x5a)
    assert buf == b"Z" * 900
    raises(ValueError, spi.init, bits=16)
    spi.deinit()
    raises(ValueError, spi.read, 1)
for _ in range(20):
    spi = SPI(1, sck=10, mosi=11, miso=12)
    del spi
    gc.collect()
adc = ADC("PA2")
assert adc.read_u16() == 16388
raises(RuntimeError, Pin, 2)
adc.deinit()
raises(ValueError, adc.read_u16)
raises(RuntimeError, ADC, 6)
pwm = PWM(20, freq=2000, duty_u16=32768)
assert pwm.freq() == 2000 and pwm.duty_u16() == 32768
assert 249990 <= pwm.duty_ns() <= 250010
pwm.init(freq=1000, duty_ns=250000)
assert pwm.duty_u16() == 16383
raises(ValueError, pwm.init, duty_ns=5, duty_u16=5)
raises(ValueError, pwm.freq, 0)
assert pwm.freq() == 1000
raises(RuntimeError, pwm.freq, 20000000)
assert pwm.freq() == 1000
pwm.duty_u16(65535)
assert pwm.duty_ns() == 1000000
pwm.deinit()
raises(ValueError, pwm.freq)
for _ in range(20):
    adc = ADC(2)
    pwm = PWM(20)
    del adc, pwm
    gc.collect()
print("PASS: hardware SPI buffers/configuration, ADC normalization, PWM units/reconfiguration and GC")

bus = I2C(0, scl=8, sda=9)
assert bus.scan() == [0x50]
assert bus.writeto(0x50, b"") == 0
raises(OSError, bus.writeto, 0x51, b"")
assert bus.writeto(0x50, b"a", stop=False) == 1
assert bus.readfrom(0x50, 2, stop=True) == b"\x00\x01"
bus.writeto(0x50, b"b", False)
bus.cancel()
bus.init(freq=400000)
bus.deinit()
print("PASS: I2C scan, empty probes, held segments, cancellation and clock changes")

events = []
p = Pin(2)
irq = p.irq(lambda pin: events.append(pin), trigger=Pin.IRQ_RISING)
fixture.fire(2)
assert events == []  # the Rust ISR must not execute Python
fixture.poll()
assert events == [p] and irq.flags() == Pin.IRQ_RISING
fixture.saturate()
fixture.fire(2)
fixture.poll()
fixture.unlock()
for _ in range(20):
    fixture.poll()
assert events == [p, p]
events.pop()
irq.trigger(Pin.IRQ_FALLING)
assert irq.trigger() == Pin.IRQ_FALLING
raises(ValueError, p.irq, lambda pin: None, hard=True)
raises(ValueError, p.irq, lambda pin: None, trigger=4)
fixture.fire(2)
p.irq(handler=None)
fixture.poll()
assert events == [p]
irq()  # detached upstream IRQ object cannot invoke a stale Python callback
fixture.poll()
assert events == [p]
p.deinit()
p = Pin(2)
irq = p.irq(lambda pin: events.append(pin))
del p
gc.collect()
raises(RuntimeError, Pin, 2)  # active IRQ roots its pin and handler
irq.trigger(0)
del irq
gc.collect()
p = Pin(2)
irq = p.irq(lambda pin: events.append(pin))
fixture.fire(2)
fixture.reset()
fixture.poll()
assert len(events) == 1
print("PASS: deferred IRQs, edge triggers, rooting, detach and reset cancellation")

from weird.storage import Flash
import vfs
import os
flash = Flash()
raises(OSError, Flash)
count = flash.ioctl(4, 0)
assert flash.ioctl(5, 0) == 4096 and count == 32
buf = bytearray(32)
flash.readblocks(0, buf, 0)
assert buf == b"\xff" * 32
raises(OSError, flash.readblocks, -1, buf)
raises(OSError, flash.readblocks, count, buf)
raises(OSError, flash.writeblocks, count - 1, buf, 4090)
raises(OSError, flash.ioctl, 6, count)
flash.writeblocks(0, b"\x00" * 32, 0)
assert flash.writeblocks(0, b"\xff" * 32, 0) < 0
flash.ioctl(6, 0)
vfs.VfsLfs2.mkfs(flash)
volume = vfs.VfsLfs2(flash)
vfs.mount(volume, "/weird-test")
with open("/weird-test/data.txt", "w") as f:
    f.write("persistent data\n" * 900)
os.rename("/weird-test/data.txt", "/weird-test/saved.txt")
vfs.umount("/weird-test")
flash.deinit()
flash = Flash()
vfs.mount(vfs.VfsLfs2(flash), "/weird-test")
with open("/weird-test/saved.txt") as f:
    assert f.read() == "persistent data\n" * 900
os.remove("/weird-test/saved.txt")
with open("/weird-test/persisted_module.py", "w") as f:
    f.write("answer = 42\n")
import sys
sys.path.append("/weird-test")
import persisted_module
assert persisted_module.answer == 42
os.remove("/weird-test/persisted_module.py")
vfs.umount("/weird-test")
flash.deinit()
raises(ValueError, flash.ioctl, 4, 0)
for _ in range(20):
    flash = Flash()
    del flash
    gc.collect()
print("PASS: partition bounds, NOR erase rules, LittleFS format/remount and GC")
assert (1 << 80) + 7 - (1 << 80) == 7
assert 100000000000000000000 // 10000000000 == 10000000000
print("PASS: upstream arbitrary-precision integers")

from machine import Timer
fired = []
timer = Timer(-1, period=10, mode=Timer.ONE_SHOT, callback=lambda t: fired.append(t))
fixture.advance(9000)
fixture.poll()
assert fired == [], "timer fired before its deadline"
fixture.advance(1000)
fixture.poll()
assert fired == [timer], "one-shot callback missing"
fixture.advance(100000)
fixture.poll()
assert fired == [timer], "one-shot callback repeated"
timer.init(period=1, callback=lambda t: fired.append(t))
gc.collect()
fixture.advance(1000)
fixture.poll()
assert len(fired) == 2, "periodic callback lost after GC"
fixture.saturate()
fixture.advance(1000)
fixture.unlock()
for _ in range(16):
    fixture.poll()
assert len(fired) == 3  # queue saturation retains one pending event
fixture.saturate()
fixture.advance(1000)
timer.deinit()
timer.init(period=20, mode=Timer.ONE_SHOT, callback=lambda t: fired.append('new'))
fixture.unlock()
for _ in range(16):
    fixture.poll()
assert len(fired) == 3, "cancelled registration invoked a callback"
fixture.advance(20000)
fixture.poll()
assert fired[-1] == 'new', "replacement callback missing"
raises(ValueError, Timer, 0)
raises(ValueError, timer.init, freq=0)
raises(ValueError, timer.init, period=0)
raises(ValueError, timer.init, hard=True)
raises(TypeError, type(timer).init, 42)
raises(TypeError, type(timer).deinit, 42)
timer.init(period=1, callback=lambda t: fired.append('reset failed'))
fixture.reset()
fixture.advance(1000)
fixture.poll()
assert fired[-1] == 'new', "timer callback survived VM reset"
print('PASS: timers, one-shot/periodic, scheduler pressure, cancellation, validation, GC and reset')

import machine
watchdog = machine.WDT(timeout=2000)
watchdog.feed()
raises(RuntimeError, machine.WDT, timeout=2000)
raises(ValueError, machine.WDT, 1)
raises(ValueError, machine.WDT, timeout=0)
raises(TypeError, type(watchdog).feed, 42)
fixture.reset()
raises(RuntimeError, watchdog.feed)
watchdog = machine.WDT(timeout=3000)
watchdog.feed()
assert machine.reset_flags() == 1
raises(SystemExit, machine.soft_reset)
print('PASS: watchdog ownership, stale handles, reset flags and upstream soft reset')
