"""Load a clock witness with the retained RC-only diagnostic loader.

Keep PIN21 held low and stop any persistent OpenOCD first. This script does no
persistent programming. Usage: python load-sram.py image.bin [openocd]
"""
from pathlib import Path
import hashlib
import re
import subprocess
import sys

root = Path(__file__).resolve().parent
image = Path(sys.argv[1]).resolve()
firmware = root / 'source-probe/loader.bin'
assert len(image.read_bytes()) == 99944
assert len(firmware.read_bytes()) == 532
ocd = sys.argv[2] if len(sys.argv) > 2 else 'openocd'


def call(commands):
    args = [ocd, '-f', 'ag32/agrv2k-tigard.cfg']
    for command in commands + ['shutdown']:
        args += ['-c', command]
    result = subprocess.run(args, capture_output=True, text=True, timeout=40)
    output = result.stdout + result.stderr
    print(output, flush=True)
    assert result.returncode == 0 and 'Error:' not in output, output
    return output


output = call(['halt', 'mdw 0x03000100'])
assert re.search(r'0x03000100:\s+40200001', output)
call(['reset halt', f'load_image {image} 0x20002000 bin',
      f'load_image {firmware} 0x20000000 bin', 'reg pc 0x20000000',
      'reg sp 0x20020000', 'resume', 'sleep 800'])
output = call(['halt', 'mdw 0x20001000 6', 'resume'])
assert re.search(r'0x20001000:\s+41473332\s+40200001\s+40801125\s+2000[0-9a-f]{4}\s+000f0002\s+00000000', output)
print('PASS:', hashlib.sha256(image.read_bytes()).hexdigest())
