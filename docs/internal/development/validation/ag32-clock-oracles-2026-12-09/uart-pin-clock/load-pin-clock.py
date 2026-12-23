from pathlib import Path as _Path
_home = _Path.home()

from pathlib import Path
import subprocess,re,os
s=Path('/tmp/ag32-parity-1209');project=s/'pin-clock-loader';image=project/'vendor-raw.bin'
assert image.stat().st_size==99944 and image.read_bytes()[:4].hex()=='40200001'
openocd=str(_home) + '/.weirdo/toolchains/2026.12.09-r1/aarch64-apple-darwin/ag32-openocd/bin/openocd'
def call(commands):
 cmd=[openocd,'-f','ag32/agrv2k-tigard.cfg']
 for c in commands+['shutdown']:cmd+=['-c',c]
 p=subprocess.run(cmd,cwd=project,capture_output=True,text=True,timeout=30);out=p.stdout+p.stderr;print(out,flush=True);assert p.returncode==0 and 'Error' not in out,out;return out
out=call(['halt','mdw 0x03000100']);assert re.search(r'0x03000100:\s+40200001',out)
call(['reset halt','load_image vendor-raw.bin 0x20002000 bin','load_image target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin 0x20000000 bin','reg pc 0x20000000','reg sp 0x20020000','resume','sleep 800'])
out=call(['halt','mdw 0x20001000 6','resume']);match=re.search(r'0x20001000:\s+41473332\s+40200001\s+40801125\s+(2000[0-9a-f]{4})\s+000f0002\s+([0-9a-f]{8})',out);assert match,out;assert int(match[2],16)&3==0,match[2]
print('PASS: vendor pin-clock image configured; CPU remains on RC, no PLL clock switch',flush=True)
