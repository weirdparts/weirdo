from pathlib import Path
import hashlib,json,os,shutil,subprocess,tarfile,tempfile
root=Path('/tmp/ag32-mask-fix');archive=Path('/tmp/ag32-release-1210-r1b/dist/ag32-fabric-2026.12.10-r1-aarch64-apple-darwin.tar.xz')
source=root/'stream/target/weirdo/prototype/fabric-eca9f43f5bc018d2';out=root/'stream-archive-final';out.mkdir(exist_ok=True)
with tempfile.TemporaryDirectory(prefix='ag32-stream-') as scratch:
 stage=Path(scratch)
 with tarfile.open(archive) as t:t.extractall(stage,filter='data')
 exe,=stage.glob('ag32-fabric-*/bin/ag32-fabric')
 for f in ['top.v','board.pcf']:shutil.copyfile(source/f,out/f)
 request=json.loads((source/'request.json').read_text());request['directory']=str(out);request['seed_waves']=[[3]];(out/'request.json').write_text(json.dumps(request,indent=2)+'\n')
 env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_'))};env['AG32_FABRIC_REPLAY_DIR']=str(out/'replay')
 with (out/'build.log').open('w') as log:subprocess.run([str(exe),'build',str(out/'request.json')],env=env,stdout=log,stderr=log,check=True,timeout=300)
 assert (out/'fabric.bin').read_bytes()==(source/'fabric.bin').read_bytes()
result={'archive_sha256':hashlib.sha256(archive.read_bytes()).hexdigest(),'fabric_sha256':hashlib.sha256((out/'fabric.bin').read_bytes()).hexdigest(),'byte_identical':True}
(out/'results.json').write_text(json.dumps(result,indent=2)+'\n');print(result)
