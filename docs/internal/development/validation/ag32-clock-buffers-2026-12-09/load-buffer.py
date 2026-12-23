from pathlib import Path as _Path
_home = _Path.home()

from pathlib import Path
import subprocess,sys,re
root=Path('/tmp/ag32-clock-parity');index=int(sys.argv[1]);image=root/f'buffer{index}-raw.bin'
firmware=Path('/tmp/ag32-parity-1209/pin-clock-loader/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin')
assert len(image.read_bytes())==99944 and len(firmware.read_bytes())==532
ocd=str(_home) + '/.weirdo/toolchains/2026.12.09-r2/aarch64-apple-darwin/ag32-openocd/bin/openocd'
def call(commands):
 args=[ocd,'-f','ag32/agrv2k-tigard.cfg']
 for c in commands+['shutdown']:args+=['-c',c]
 p=subprocess.run(args,capture_output=True,text=True,timeout=30)
 out=p.stdout+p.stderr;print(out,flush=True);assert p.returncode==0 and 'Error:' not in out,out
 return out
out=call(['halt','mdw 0x03000100']);assert re.search(r'0x03000100:\s+40200001',out)
call(['reset halt',f'load_image {image} 0x20002000 bin',f'load_image {firmware} 0x20000000 bin','reg pc 0x20000000','reg sp 0x20020000','resume','sleep 800'])
out=call(['halt','mdw 0x20001000 6','resume']);assert re.search(r'0x20001000:\s+41473332\s+40200001\s+40801125\s+2000[0-9a-f]{4}\s+000f0002\s+00000000',out),out
print('PASS: buffer',index,'configured, processor remains on RC',flush=True)
