"""Correct one data-only declaration in already independently recompiled candidates.

Rust/Yosys binaries stay byte-identical. Repack twice, compare, then execute all
five real-synthesis image cases from each final archive before publication.
"""
from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import calendar,hashlib,json,os,shutil,subprocess,tarfile,tempfile,time
repo=_repo;old=Path('/tmp/ag32-release-1210-r1');out=Path('/tmp/ag32-release-1210-r1b')
prior=json.loads((old/'qualification.json').read_text());cases=json.loads((old/'cases.json').read_text());jobs=json.loads((old/'package-jobs.json').read_text())
source=repo/'crates/weird-agrv2k/data/synth/ag32_brams.txt';results={};manifest=out/'qualification.json'
if manifest.exists():results=json.loads(manifest.read_text())
(out/'dist').mkdir(exist_ok=True);(out/'work').mkdir(exist_ok=True)
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def run(args,log,env=None):
 with log.open('a') as f:p=subprocess.run(args,stdout=f,stderr=f,env=env,timeout=900)
 assert p.returncode==0,(args,log,p.returncode)
# No Rust, lockfile, crate or Yosys build input changed after the independently
# recompiled candidates. The complete data-tree comparison below permits one file.
subprocess.run(['git','diff','--exit-code','2102a22','HEAD','--','crates/weird-agrv2k/src','crates/weird-agrv2k/build.rs','crates/weird-agrv2k/Cargo.toml','Cargo.lock','toolchains/yosys'],cwd=repo,check=True)
for name,host,_,_ in jobs:
 if host in results:
  assert sha(out/'dist'/results[host]['archive'])==results[host]['archive_sha256'];continue
 previous=prior[host];archive=old/'dist'/previous['archive'];assert sha(archive)==previous['archive_sha256']
 work=out/'work'/host;work.mkdir(exist_ok=True)
 with tarfile.open(archive) as t:t.extractall(work,filter='data')
 engine,=work.glob('ag32-fabric-*');binary=engine/'bin/ag32-fabric';binary_sha=sha(binary)
 for p in (engine/'data').rglob('*'):
  if not p.is_file():continue
  rel=p.relative_to(engine/'data');current=repo/'crates/weird-agrv2k/data'/rel
  if rel.as_posix()=='synth/ag32_brams.txt':
   before=p.read_text();after=source.read_text();assert before!=after
   assert after.replace('# The native map does not implement a programmable read-register INIT.\n\t\trdinit zero;','rdinit any;')==before
   shutil.copyfile(source,p)
  else:assert p.read_bytes()==current.read_bytes(),rel
 assert sha(binary)==binary_sha
 # Same canonical owner/order/timestamp recipe as package-ag32-fabric.sh.
 stamp=calendar.timegm((2026,12,10,0,0,0));env=dict(os.environ,TZ='UTC')
 for p in [engine]+list(engine.rglob('*')):os.utime(p,(stamp,stamp),follow_symlinks=False)
 listing=work/'files';listing.write_text('\n'.join(sorted(str(p.relative_to(work)) for p in [engine]+list(engine.rglob('*'))))+'\n')
 owner=['--owner=0','--group=0','--numeric-owner'] if 'GNU' in subprocess.check_output(['tar','--version'],text=True) else ['--uid','0','--gid','0']
 final=out/'dist'/archive.name;repro=out/'work'/(archive.name+'.repro')
 for destination in [final,repro]:
  with destination.open('wb') as target:
   tar=subprocess.Popen(['tar','-cf','-','--no-recursion','--no-xattrs','--no-acls']+owner+['-T','files'],cwd=work,stdout=subprocess.PIPE,env=dict(env,COPYFILE_DISABLE='1'))
   xz=subprocess.run(['xz','-9','-T0'],stdin=tar.stdout,stdout=target,env=env);tar.stdout.close();assert tar.wait()==xz.returncode==0
 assert sha(final)==sha(repro);repro.unlink();digest=sha(final)
 (out/'dist'/(archive.name+'.sha256')).write_text(digest+'  '+archive.name+'\n')
 # Use the same unpacked final payload for checks; verify its complete binary
 # and data tree against the published archive before running it.
 with tarfile.open(final) as t:
  for member in t.getmembers():
   if member.isfile():
    data=t.extractfile(member).read();assert data==(work/member.name).read_bytes(),member.name
 images={};clean={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_','WEIRDO_AG32_'))}
 # Docker only binds the user workspace on this machine, not /tmp.
 smoke=work if 'darwin' in host else _tools / 'ag32-package-smoke-1210-r1b'/host
 if smoke!=work:
  smoke.mkdir(parents=True,exist_ok=True);shutil.copytree(engine,smoke/engine.name)
 exe=smoke/engine.name/'bin/ag32-fabric'
 def command(arguments):
  if 'darwin' in host:return [str(exe)]+arguments
  arch='arm64' if host.startswith('aarch64') else 'amd64'
  return ['docker','run','--rm','--platform','linux/'+arch,'-v',str(smoke)+':/work','-w','/work','ubuntu:24.04','/work/'+str(exe.relative_to(smoke))]+arguments
 for tag,c in cases.items():
  src=Path(c['source'])
  for n in ['top.v','board.pcf']:shutil.copyfile(src/n,smoke/n)
  req=json.loads((src/'request.json').read_text());req['directory']=str(smoke) if 'darwin' in host else '/work';req['seed_waves']=[[c['seed']]]
  (smoke/'request.json').write_text(json.dumps(req,indent=2)+'\n')
  run(command(['build',str(smoke/'request.json') if 'darwin' in host else '/work/request.json']),out/(name+'-'+tag+'-smoke.log'),clean)
  actual=sha(smoke/'fabric.bin');assert actual==c['sha256'],(host,tag,actual,c['sha256']);images[tag]=actual
 results[host]=dict(previous,archive_sha256=digest,images=images,binary_sha256=binary_sha,previous_archive_sha256=previous['archive_sha256'],data_only_correction='synth/ag32_brams.txt: masked read-register initialization constrained to zero; all Rust/Yosys inputs and binary bytes unchanged',byte_identical_rebuild=True)
 manifest.write_text(json.dumps(results,indent=2)+'\n')
 shutil.rmtree(engine)
 if smoke!=work:shutil.rmtree(smoke/engine.name)
 # Old candidates were never published; retain their digests and logs, not
 # duplicate superseded archives on a nearly full development disk.
 archive.unlink()
 print(host,digest,'binary unchanged, corrected archive reproducible, five image cases passed',flush=True)
