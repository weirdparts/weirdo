"""Tigard V1.1 only. SRST drives IO5, UART TX drives PIN21. No SWD session may be open."""
from ctypes import CDLL, c_char_p, c_int, c_ubyte, c_void_p
from ctypes.util import find_library
import sys
import time

import serial

if not __debug__ or len(sys.argv) != 3 or not sys.argv[1]:
    sys.exit("Usage: python3 stimulus.py TIGARD_SERIAL UART_DEVICE")

lib = CDLL(find_library("ftdi1"))


def bind(name, *args, result=c_int):
    fn = getattr(lib, "ftdi_" + name)
    fn.argtypes = list(args)
    fn.restype = result
    return fn


new = bind("new", result=c_void_p)
release = bind("free", c_void_p, result=None)
select = bind("set_interface", c_void_p, c_int)
open_b = bind("usb_open_desc", c_void_p, c_int, c_int, c_char_p, c_char_p)
close_b = bind("usb_close", c_void_p)
bitmode = bind("set_bitmode", c_void_p, c_ubyte, c_ubyte)
baud = bind("set_baudrate", c_void_p, c_int)
write = bind("write_data", c_void_p, c_char_p, c_int)
reset = bind("disable_bitbang", c_void_p)


def drive(data):
    assert write(ctx, data, len(data)) == len(data)
    time.sleep(0.08)


def uart(n):
    assert tx.write(b"\x55" * n) == n
    tx.flush()
    time.sleep(0.08)


def stimulate():
    # The initial SWD idle value is 0x18. Change only bit 5.
    low, high = b"\x18", b"\x38"
    drive(low)
    tx.break_condition = True
    time.sleep(0.08)
    input("Start capture with both inputs low, then press return.\n")
    drive((high + low) * 32768)
    tx.break_condition = False
    time.sleep(0.08)
    uart(4096)
    # With PIN21 stationary high, only the combinational path can clock.
    drive((high + low) * 65536)
    tx.break_condition = True
    time.sleep(0.08)
    drive(high)
    # On release a registered gate still holds the previous falling-edge sample.
    tx.break_condition = False
    time.sleep(0.08)
    uart(20480)
    drive(low)
    uart(4096)
    input("Stop capture before releasing IO5, then press return.\n")


with serial.Serial(sys.argv[2], 12000000, timeout=1) as tx:
    ctx = new()
    assert ctx
    try:
        assert select(ctx, 2) == 0
        assert open_b(ctx, 0x0403, 0x6010, b"Tigard V1.1", sys.argv[1].encode()) == 0
        try:
            assert bitmode(ctx, 0x3b, 1) == 0
            try:
                assert baud(ctx, 600000) == 0
                stimulate()
            finally:
                reset(ctx)
        finally:
            close_b(ctx)
    finally:
        release(ctx)
