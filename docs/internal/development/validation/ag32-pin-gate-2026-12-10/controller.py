"""Keep one UART handle across upload/capture. Load SRAM separately, never via RPC.

Requires pyserial and an already running OpenOCD with tigard-enable-control.cfg.
Commands: low, high, enable 0|1, phase, stim BAUD BYTE COUNT, quit.
The test waits 1.2 seconds after capture starts before stimulus or phase changes.
"""
import socket
import sys
import time
import serial


def enable(value):
    assert value in (0, 1)
    with socket.create_connection(('127.0.0.1', 6635), 3) as connection:
        connection.sendall(f'capture {{ftdi set_signal GATE_EN {value}}}\x1a'.encode())
        output = b''
        while not output.endswith(b'\x1a'):
            output += connection.recv(4096)
    assert b'Error' not in output, output


with serial.Serial('/dev/cu.usbserial-TG1118a00', 115200, timeout=.1) as port:
    port.break_condition = True
    print('CLOCK LOW; READY', flush=True)
    try:
        for line in sys.stdin:
            command = line.split()
            if not command:
                continue
            if command[0] == 'low':
                port.break_condition = True
            elif command[0] == 'high':
                port.break_condition = False
            elif command[0] == 'enable':
                enable(int(command[1]))
            elif command[0] == 'phase':
                time.sleep(1.2)
                enable(1)
            elif command[0] == 'stim':
                baud, value, count = map(int, command[1:])
                assert 0 <= value <= 255 and 0 <= count <= 10000
                time.sleep(1.2)
                port.baudrate = baud
                port.write(bytes([value]) * count)
                port.flush()
                time.sleep(.05)
            elif command[0] == 'quit':
                break
            else:
                raise ValueError(command)
            print('DONE', *command, flush=True)
    finally:
        port.break_condition = False
