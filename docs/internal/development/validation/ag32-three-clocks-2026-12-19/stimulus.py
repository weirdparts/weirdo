"""Tigard V1.1 only. PIN21 uses UART TX, PIN5 uses SRST. Close SWD first."""
import subprocess
import sys
import time

import serial


def exercise(mode, driver, tigard, uart):
    # For reverse loads, keep UART break asserted from startup
    # through the first IO5 fill. The UART must already be at 12 Mbaud.
    with subprocess.Popen([driver, tigard], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, bufsize=1) as pulse:
        def send(count):
            print(750000, count, 1, file=pulse.stdin, flush=True)
            assert pulse.stdout.readline().strip() == f"sent 750000 {count} 1"

        assert pulse.stdout.readline().startswith("ready")
        input("Start capture, then press return.\n")
        if mode == "reverse":
            assert uart.break_condition
            send(1280)
            uart.break_condition = False
            time.sleep(0.2)
        if mode == "overlap":
            from concurrent.futures import ThreadPoolExecutor
            with ThreadPoolExecutor(max_workers=1) as pool:
                writing = pool.submit(uart.write, b"\x55" * 196608)
                time.sleep(0.015)
                send(262144)
                assert writing.result() == 196608
            uart.flush()
        else:
            n = 20480 if mode == "div" else 51200 if mode == "reverse" else 256
            assert uart.write(b"\x55" * n) == n
            uart.flush()
            time.sleep(0.2)
            if mode != "reverse":
                send(65536 if mode == "div" else 262144)
        input("Stop capture, then press return.\n")
        pulse.stdin.close()
        assert pulse.wait() == 0


if not __debug__:
    sys.exit("Run with assertions enabled")
if __name__ == "__main__":
    if len(sys.argv) != 5 or sys.argv[1] not in ("div", "read", "overlap"):
        sys.exit("usage: stimulus.py div|read|overlap PULSE TIGARD_SERIAL UART_DEVICE")
    with serial.Serial(sys.argv[4], 12000000, timeout=0.2) as port:
        exercise(*sys.argv[1:4], port)
