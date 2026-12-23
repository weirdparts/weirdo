from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import subprocess,shutil
root=Path('/tmp/ag32-ram-policy');python=str(_tools) + '/venv/bin/python';elf=root/'project/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app'
for name,mode,negative in [('cycle-old','old',0),('cycle-new','new',0),('cycle-hold','hold',0),('cycle-negative','new',1)]:
 if name!='cycle-old':
  if (root/'active-replay').exists():shutil.rmtree(root/'active-replay')
  subprocess.run(['python3',str(root/'prepare-cycle.py'),mode,str(negative)],check=True)
  with (root/(name+'-build.log')).open('w') as log:subprocess.run(['python3',str(root/'run.py'),'--source','build'],stdout=log,stderr=log,check=True)
 print('built',name,flush=True)
 with (root/(name+'-run.log')).open('w') as log:subprocess.run(['python3',str(root/'run.py'),'--source','run',str(elf),'--no-monitor'],stdout=log,stderr=log,check=True)
 with (root/(name+'-results.log')).open('w') as log:p=subprocess.run([python,str(root/'check-cycle.py'),name,mode,'1' if negative else '3',str(negative)],stdout=log,stderr=log)
 subprocess.run(['python3',str(root/'save-case.py'),name],check=True)
 print('checked',name,'returncode',p.returncode,flush=True)
 if p.returncode:raise SystemExit(p.returncode)
