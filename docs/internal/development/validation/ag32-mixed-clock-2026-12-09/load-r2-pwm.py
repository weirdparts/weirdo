from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import os,subprocess,serial,time,re,json,hashlib,shutil
s=Path('/tmp/ag32-parity-1209');d=s/'managed-r2/wpwf'
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','WEIRDO_AG32_'))}
env.update(PATH=str(_tools) + '/bin:'+env['PATH'],WEIRDO_AG32_PROBE_CFG='ag32/agrv2k-tigard.cfg')
cli=str(s/'weirdo-r2')
subprocess.run([cli,'sync'],cwd=d,env=env,check=True)
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.2) as port:
    port.reset_input_buffer()
    run=subprocess.run([cli,'run','--no-monitor'],cwd=d,env=env,check=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=1200)
    print(run.stdout,end='',flush=True)
    image=Path(re.findall(r'Fabric image: (.+)',run.stdout)[-1])
    boot=b'';end=time.time()+2
    while time.time()<end:boot+=port.read(256)
    print('boot',repr(boot),flush=True)
    assert b'clk up' in boot and boot.decode().split()[2:] == ['00000960','00000258','00000960','00000258'],boot
(s/'r2-pwm-images.json').write_text(json.dumps({'image_sha256':hashlib.sha256(image.read_bytes()).hexdigest(),'image':str(image),'system_mhz':124,'core_mhz':248,'period_ticks':2400,'high_ticks':600},indent=2)+'\n')
p=d/'target/weirdo/prototype/release'
if p.exists():shutil.rmtree(p)
print('PASS: managed 124/248 MHz PWM loaded, both tick readbacks exact; external capture still pending',flush=True)
