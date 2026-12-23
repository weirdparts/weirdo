from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

import pathlib,subprocess,sys,shutil
root=pathlib.Path('/tmp/ag32-ram-policy');mode=sys.argv[1];label='fixed-'+mode
p=subprocess.run([str(_tools) + '/venv/bin/python',str(root/'check-cpu.py'),mode,'10'])
for suffix in ('rounds.txt','results.json'):
 shutil.copyfile(root/(mode+'-'+suffix),root/(label+'-'+suffix))
raise SystemExit(p.returncode)
