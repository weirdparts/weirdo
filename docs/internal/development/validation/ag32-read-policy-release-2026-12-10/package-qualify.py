"""Sequential four-host packaging, forced recompile/repro and archive smoke builds.

Run only after the timed routing comparison and source checks finish. The
engine source VERSION must already be set to the qualified release version.
"""
from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import hashlib,json,os,re,shutil,subprocess,sys,tarfile,time
ROOT=_repo
OUT=Path('/tmp/ag32-release-1210-r2')
TARGET=_tools / 'weirdo-place/target'
VERSION='2026.12.10-r2'
assert f'pub const VERSION: &str = "{VERSION}";' in (ROOT/'crates/weird-agrv2k/src/lib.rs').read_text()
CASES=json.loads((OUT/'cases.json').read_text())
jobs=json.loads((OUT/'package-jobs.json').read_text())
if len(sys.argv)>1:jobs=[j for j in jobs if j[0] in sys.argv[1:]]

def digest(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def run(command,log,env=None,cwd=ROOT,timeout=None):
 with log.open('a') as stream:
  result=subprocess.run(command,cwd=cwd,env=env,stdout=stream,stderr=stream,timeout=timeout)
 assert result.returncode==0,(command,log,result.returncode)
def platform_command(host,work,executable,arguments):
 if 'darwin' in host:return [str(executable)]+arguments
 arch='arm64' if host.startswith('aarch64') else 'amd64'
 return ['docker','run','--rm','--platform','linux/'+arch,'-e','XDG_CACHE_HOME=/work/cache','-v',str(work)+':/work','-w','/work','ubuntu:24.04','/work/'+str(executable.relative_to(work))]+arguments

results={}
manifest=OUT/'qualification.json'
if manifest.exists():results=json.loads(manifest.read_text())
for name,host,yosys,glibc in jobs:
 if host in results:
  assert results[host]['archive_sha256']==digest(OUT/'dist'/results[host]['archive'])
  print('already qualified',host,flush=True);continue
 stagefile=OUT/'reproduced.json'
 stages=json.loads(stagefile.read_text()) if stagefile.exists() else {}
 archive=f'ag32-fabric-{VERSION}-{host}.tar.xz';original=OUT/'dist'/archive
 if host in stages:
  sha=digest(original);assert sha==stages[host]['archive_sha256']
  print('retained reproducible archive',host,sha,flush=True)
 else:
  if shutil.disk_usage(OUT).free<800*1024**2:raise RuntimeError('less than 800 MiB free before build')
  env=dict(os.environ,YOSYS_DIR='/tmp/ag32-next/'+yosys,CARGO_TARGET_DIR=str(TARGET))
  if glibc:env['GLIBC']=glibc
  for folder in ['dist','repro']:(OUT/folder).mkdir(exist_ok=True)
  run(['sh','scripts/package-ag32-fabric.sh',host,str(OUT/'dist')],OUT/(name+'-package.log'),env)
  archive=f'ag32-fabric-{VERSION}-{host}.tar.xz';original=OUT/'dist'/archive
  sha=digest(original)
  run(['cargo','clean','--release','-p','weird-agrv2k','--target',host],OUT/(name+'-repro.log'),env)
  run(['sh','scripts/package-ag32-fabric.sh',host,str(OUT/'repro')],OUT/(name+'-repro.log'),env)
  assert digest(OUT/'repro'/archive)==sha,(host,'repro mismatch')
  (OUT/'repro'/archive).unlink()
  stages[host]={'archive':archive,'archive_sha256':sha,'engine_recompiled':True,'byte_identical_rebuild':True}
  stagefile.write_text(json.dumps(stages,indent=2)+'\n')
 # This task owns its unpacked stage and each new cross-target build cache.
 work=(OUT/'smoke'/host if 'darwin' in host else _tools / 'ag32-package-smoke-1210-r2'/host);work.mkdir(parents=True,exist_ok=True)
 with tarfile.open(original) as t:t.extractall(work,filter='data')
 engine=work/f'ag32-fabric-{VERSION}-{host}'
 exe=engine/'bin/ag32-fabric'
 clean_env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_','WEIRDO_AG32_'))}
 clean_env['XDG_CACHE_HOME']=str(work/'cache')
 cmd=platform_command(host,work,exe,['--capabilities'])
 p=subprocess.run(cmd,env=clean_env,cwd=ROOT,capture_output=True,text=True,timeout=120)
 (OUT/(name+'-capabilities.log')).write_text(p.stdout+p.stderr)
 assert p.returncode==0,p.stderr
 caps=json.loads(p.stdout);assert caps['format']==1 and caps['pin_clock']['registered_enable_pin']==5 and caps['pin_clock']['max_hz']==500000,caps
 images={}
 for case,config in CASES.items():
  source=Path(config['source'])
  for f in ['top.v','board.pcf']:shutil.copyfile(source/f,work/f)
  request=json.loads((source/'request.json').read_text());request['directory']=str(work) if 'darwin' in host else '/work';request['seed_waves']=[[config['seed']]]
  (work/'request.json').write_text(json.dumps(request,indent=2)+'\n')
  request_arg=str(work/'request.json') if 'darwin' in host else '/work/request.json'
  run(platform_command(host,work,exe,['build',request_arg]),OUT/(name+'-'+case+'-smoke.log'),clean_env,timeout=900)
  shutil.rmtree(work/'cache',ignore_errors=True)
  actual=digest(work/'fabric.bin');assert actual==config['sha256'],(host,case,actual,config['sha256'])
  saved=work/'results'/case;saved.mkdir(parents=True,exist_ok=True)
  for f in ['top.v','board.pcf','request.json','fabric.bin','build.log']:
   if (work/f).is_file():shutil.copyfile(work/f,saved/f)
  images[case]=actual
 results[host]={'archive':archive,'archive_sha256':sha,'engine_recompiled':True,'byte_identical_rebuild':True,'capabilities':caps,'images':images}
 manifest.write_text(json.dumps(results,indent=2)+'\n')
 # Do not remove shared dependency/source/Yosys trees. Per-host outputs can be
 # recreated from the qualified archive and are not needed by the next host.
 shutil.rmtree(engine)
 cache=TARGET/host
 if cache.exists():shutil.rmtree(cache)
 print(host,'recompiled archive reproducible; seven archived image smokes passed',sha,flush=True)
