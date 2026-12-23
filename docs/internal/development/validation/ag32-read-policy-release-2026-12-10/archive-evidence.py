from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import json,shutil,hashlib
repo=_repo;src=Path('/tmp/ag32-release-1210-r2');dest=repo/'docs/internal/development/validation/ag32-read-policy-release-2026-12-10';dest.mkdir(exist_ok=True)
def copy(p,name):
 q=dest/name;q.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(p,q)
for p in src.glob('*.log'):copy(p,'logs/'+p.name)
for name in ['source-git-verification.json','hosted-ci.json','pr-status.json','removed-devdb-cache.json','removed-managed-cpu-cache.json','archive-evidence.py','qualification.json','reproduced.json','binary-checks.json','published-api.json','published-verified.json','cases.json','package-jobs.json','managed-environment.json','generated-weird.toml','engine-commit.txt','cli-source-commit.txt','cli-identity.json','latest-before.json','latest-after.json','r1-release-before.json','r1-release-after.md','removed-engine-cache.json','removed-cli-cache.json','release-notes.md','package-qualify.py','check-binaries.py','publish.py','finalize-cli.py','qualify-managed.py','check-ag32-release.sh']:
 copy(src/name,name)
copy(repo/'crates/weirdo/src/toolchain/2026.12.10-r2.toml','toolchain.toml')
copy(repo/'crates/weirdo/src/toolchain/2026.12.10-r1.toml','previous-toolchain.toml')
for p in (src/'dist').glob('*.sha256'):copy(p,'checksums/'+p.name)
for name,cfg in json.loads((src/'cases.json').read_text()).items():
 for f in ['top.v','board.pcf','request.json']:copy(Path(cfg['source'])/f,'corpus/'+name+'/'+f)
for host in json.loads((src/'qualification.json').read_text()):
 work=src/'smoke'/host if 'darwin'in host else _tools / 'ag32-package-smoke-1210-r2'/host
 for p in (work/'results').rglob('*'):
  if p.is_file():copy(p,'hosts/'+host+'/'+str(p.relative_to(work/'results')))
for name in ['write-first','no-change','wbig12']:
 for p in (src/'managed'/name).rglob('*'):
  if p.is_file():copy(p,'managed/'+name+'/'+str(p.relative_to(src/'managed'/name)))
for p in src.glob('*-elf.log'):copy(p,'logs/'+p.name)
(dest/'.gitattributes').write_text('managed/*/rounds.txt -text -diff\n')
manifest=[{'file':str(p.relative_to(dest)),'bytes':p.stat().st_size,'sha256':hashlib.sha256(p.read_bytes()).hexdigest()}for p in sorted(dest.rglob('*'))if p.is_file()and p.name!='manifest.json'and'__pycache__'not in p.parts]
(dest/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n');print('Archived',len(manifest),'files')
