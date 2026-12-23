from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import hashlib,json,re,shutil,subprocess,tarfile
root=Path('/tmp/ag32-release-1210-r2');work=_tools / 'ag32-package-smoke-1210-r2/binary-check';work.mkdir(exist_ok=True);results={}
for host,r in json.loads((root/'qualification.json').read_text()).items():
 data={}
 with tarfile.open(root/'dist'/r['archive'])as t:
  for m in t.getmembers():
   if m.isfile() and '/data/' in m.name:
    relative=m.name.split('/data/',1)[1];raw=t.extractfile(m).read();original=_repo / 'crates/weird-agrv2k/data'/relative;assert raw==original.read_bytes(),(host,relative);data[relative]=hashlib.sha256(raw).hexdigest()
  member,=[m for m in t.getmembers()if m.name.endswith('/bin/ag32-fabric')];binary=work/'ag32-fabric';binary.write_bytes(t.extractfile(member).read());binary.chmod(0o755)
 command=[str(binary),'--version']
 if 'linux' in host:
  arch='arm64'if host.startswith('aarch64')else'amd64';command=['docker','run','--rm','--platform','linux/'+arch,'-v',str(work)+':/work','ubuntu:24.04','/work/ag32-fabric','--version']
 p=subprocess.run(command,capture_output=True,text=True,timeout=120);assert p.returncode==0 and p.stdout.strip()=='ag32-fabric 2026.12.10-r2',(host,p.stdout,p.stderr)
 info={'data_files':len(data),'data_tree_sha256':hashlib.sha256(json.dumps(data,sort_keys=True).encode()).hexdigest(),'binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'version':p.stdout.strip(),'file':subprocess.check_output(['file',str(binary)],text=True).strip()}
 if 'linux' in host:
  text=subprocess.check_output(['/opt/homebrew/opt/llvm/bin/llvm-readobj','--version-info',str(binary)],text=True);(root/(host+'-elf.log')).write_text(text)
  versions=[tuple(map(int,v.split('.')))for v in re.findall(r'Name: GLIBC_([0-9.]+)',text)];assert versions and max(versions)<=(2,28),versions;info['newest_glibc']='.'.join(map(str,max(versions)))
 results[host]=info;binary.unlink()
(root/'binary-checks.json').write_text(json.dumps(results,indent=2)+'\n');print(json.dumps(results,indent=2))
shutil.rmtree(work)
