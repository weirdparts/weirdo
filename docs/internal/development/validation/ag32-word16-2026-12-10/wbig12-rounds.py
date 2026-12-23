from pathlib import Path
import hashlib, json, re, time
import serial

root = Path('/tmp/ag32-word16')
project = Path('/tmp/ag32-release-1210-r1b/managed/wbig12')
fabric, = (project/'target/weirdo/prototype').glob('fabric-*/fabric.bin')
firmware = project/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin'
assert hashlib.sha256(fabric.read_bytes()).hexdigest() == '52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'
assert hashlib.sha256((fabric.parent/'top.v').read_bytes()).hexdigest() == '4bc1bcfc7c6913f953eafe7d545aa767d647e3a6a2a44c2b2e2e965d1ac16652'
with serial.Serial('/dev/cu.usbserial-TG1118a00', 115200, timeout=.1) as port:
    time.sleep(.1)
    port.reset_input_buffer()
    raw = b''
    for i in range(10):
        port.write(b'r')
        port.flush()
        deadline = time.monotonic()+20
        one = b''
        while time.monotonic() < deadline:
            one += port.read(1024)
            if b'round ' in one and b'\n' in one[one.index(b'round '):]: break
        raw += one
        (root/'wbig12-rounds.txt').write_bytes(raw)
        rows = re.findall(rb'round ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8}) ([0-9a-f]{8})', one)
        assert len(rows) == 1, (i, one)
        rnd, steps, got, expected, bad = map(lambda x: int(x, 16), rows[0])
        assert rnd == i+1 and steps == 1000 and got == expected and bad == 0, rows
out = {'rounds':10, 'steps_per_round':1000, 'bad':0, 'fabric_sha256':hashlib.sha256(fabric.read_bytes()).hexdigest(), 'firmware_sha256':hashlib.sha256(firmware.read_bytes()).hexdigest()}
(root/'wbig12-results.json').write_text(json.dumps(out, indent=2)+'\n')
print(json.dumps(out))
