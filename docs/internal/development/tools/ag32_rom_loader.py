#!/usr/bin/env python3
"""Client for the AG32 mask-ROM UART loader, through any 3.3 V USB-UART.

Needs pyserial. The chip must be in the loader: BOOT0 high, BOOT1 low at reset.
Run with a port to identify the chip and read the option bytes; nothing is written.
erase_sectors() and write() change flash and are only reachable from Python.
"""
# Quirks handled: the ROM's baud lands about 2.5 % below the sync rate, and it drops back-to-back
# bytes unless the host sends two stop bits. Verified on a Diretta board on 2026-11-26.
import serial, struct, time, sys
ACK, NACK, BUSY = 0x79, 0x1F, 0x76
class RomError(Exception): pass
def _xor(b):
    x = 0
    for c in b: x ^= c
    return x
class Rom:
    def __init__(self, port, baud=57600, skew=0.975):
        self.s = serial.Serial(port, baud, timeout=0.5, write_timeout=1); self.baud = baud; self.skew = skew
    def sync(self, tries=4):
        self.s.stopbits = serial.STOPBITS_ONE; self.s.baudrate = self.baud; time.sleep(0.05); self.s.reset_input_buffer()
        for _ in range(tries):
            self.s.write(b'\x7f'); r = self.s.read(1)
            if r and r[0] in (ACK, NACK): break
        else: raise RomError("no answer to sync")
        self.s.baudrate = int(self.baud * self.skew); self.s.stopbits = serial.STOPBITS_TWO; time.sleep(0.05); self.s.reset_input_buffer()
        return r[0]
    def _ack(self, what, timeout=1.0):
        t = time.time()
        while time.time() - t < timeout:
            r = self.s.read(1)
            if not r: continue
            if r[0] == BUSY: continue
            if r[0] == ACK: return
            raise RomError("%s: got 0x%02x" % (what, r[0]))
        raise RomError("%s: timeout" % what)
    def _cmd(self, c): self.s.write(bytes((c, c ^ 0xFF))); self._ack("command 0x%02x" % c)
    def _addr(self, a):
        raw = struct.pack(">I", a); self.s.write(raw + bytes((_xor(raw),))); self._ack("address 0x%08x" % a)
    def get(self):
        self._cmd(0x00); n = self.s.read(1)[0] + 1; d = self.s.read(n); self._ack("GET end"); return d[0], list(d[1:])
    def get_version(self):
        self._cmd(0x01); d = self.s.read(3); self._ack("GET_VERSION end"); return d
    def get_id(self):
        self._cmd(0x02); n = self.s.read(1)[0] + 1; d = self.s.read(n); self._ack("GET_ID end"); return d
    def _read_chunk(self, addr, n):
        self._cmd(0x13); self._addr(addr)
        raw = struct.pack(">H", n - 1); self.s.write(raw + bytes((_xor(raw),))); self._ack("read length")
        d = self.s.read(n)
        if len(d) != n: raise RomError("short read %d/%d at 0x%08x" % (len(d), n, addr))
        return d
    def read(self, addr, size, chunk=256):
        out = bytearray(); self.retries = getattr(self, 'retries', 0)
        while len(out) < size:
            n = min(chunk, size - len(out))
            for attempt in range(4):
                try:
                    out += self._read_chunk(addr + len(out), n); break
                except RomError:
                    if attempt == 3: raise
                    # let any stray bytes drain before trying the chunk again
                    self.retries += 1; time.sleep(0.3); self.s.reset_input_buffer()
        return bytes(out)
    def erase_sectors(self, sectors):
        sectors = list(sectors)
        if not sectors or any(n < 0 or n > 63 for n in sectors): raise ValueError("sector outside 0..63 (4 KiB each, 256 KiB main flash)")
        self._cmd(0x44)
        payload = bytearray(struct.pack(">H", len(sectors) - 1))
        for n in sectors: payload += struct.pack(">H", n)
        self.s.write(bytes(payload) + bytes((_xor(payload),))); self._ack("erase", timeout=20.0)
    def write(self, addr, data):
        if not (0x80000000 <= addr and addr + len(data) <= 0x80040000): raise ValueError("write outside main flash")
        for off in range(0, len(data), 256):
            piece = data[off:off + 256]
            self._cmd(0x33); self._addr(addr + off)
            payload = struct.pack(">H", len(piece) - 1) + piece
            self.s.write(payload + bytes((_xor(payload),))); self._ack("write", timeout=5.0)
if __name__ == '__main__':
    if len(sys.argv) != 2: sys.exit("usage: ag32_rom_loader.py SERIAL_PORT")
    r = Rom(sys.argv[1]); print("sync: 0x%02x" % r.sync())
    v, cmds = r.get(); print("GET: version 0x%02x commands %s" % (v, " ".join("%02x" % c for c in cmds)))
    print("GET_ID:", r.get_id().hex())
    print("option bytes:", r.read(0x81000000, 64).hex())
    print("flash 0x80000000:", r.read(0x80000000, 32).hex())
