from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os, subprocess, serial, time, re, json, hashlib, shutil
s = Path('/tmp/ag32-parity-1209')
d = s/'managed-r2/wsplit'
env = {k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_', 'AG32_FABRIC_', 'NPR_', 'WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'], WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
cli = str(s/'weirdo-r2')
subprocess.run([cli, 'sync'], cwd=d, env=env, check=True)
def read(port, seconds, line=False):
    out = b''
    end = time.time()+seconds
    while time.time()<end:
        out += port.read(256)
        if line and b'\r\n' in out: break
    return out
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as port:
    port.reset_input_buffer()
    run = subprocess.run([cli,'run','--no-monitor'],cwd=d,env=env,check=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=1200)
    print(run.stdout, end='', flush=True)
    uploaded = Path(re.findall(r'Fabric image: (.+)',run.stdout)[-1])
    boot = read(port,1)
    print('boot',repr(boot),flush=True)
    assert b'bus up' in boot
    for cmd in ['k','f','b','m','d']:
        for i in range(10):
            port.write(cmd.encode())
            out = read(port,15,True)
            print(cmd,i+1,repr(out),flush=True)
            words = out.decode().split()
            if cmd == 'k': assert words == ['0bebc200'], words
            elif cmd == 'f':
                a,b = [int(w,16) for w in words]
                assert abs(a/b-.5)<.005,(a,b)
            else: assert words == ['00000000'] * {'b':2,'m':1,'d':4}[cmd],words
manifest = {'image_sha256':hashlib.sha256(uploaded.read_bytes()).hexdigest(), 'image':str(uploaded), 'system_mhz':200,'core_mhz':100, 'rounds_per_command':10}
(s/'r2-split-images.json').write_text(json.dumps(manifest,indent=2)+'\n')
p=d/'target/weirdo/prototype/release'
if p.exists():shutil.rmtree(p)
print('PASS: managed 200/100 MHz clock ratio, bus words, RAM and repeat-read stability',flush=True)
