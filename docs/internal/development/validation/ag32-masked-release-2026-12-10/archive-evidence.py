from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import shutil, hashlib, json

repo = _repo
src = Path('/tmp/ag32-release-1210-r1b')
old = Path('/tmp/ag32-release-1210-r1')
dst = repo/'docs/internal/development/validation/ag32-masked-release-2026-12-10'
dst.mkdir(exist_ok=True)
def copy(p, relative):
    q=dst/relative; q.parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(p,q)
for p in src.glob('*.log'): copy(p,'logs/final/'+p.name)
for p in old.glob('*.log'): copy(p,'logs/initial/'+p.name)
for name in ['qualification.json','previous-qualification.json','published-verified.json','published-api.json','cases.json','package-jobs.json','managed-environment.json','sdk-verified.json','repack-qualified.py','release-notes.md','engine-commit.txt','run-managed.py','check-stream.py','wbig12-rounds.py','finalize-cli.py','check-ag32-release.sh']:
    copy(src/name,name)
for name in ['package-qualify.py','reproduced.json']:
    copy(old/name,'initial/'+name)
for name in ['release-tests.log','clippy-release.log']:
    copy(Path('/tmp/ag32-mask-fix')/name,'logs/source/'+name)
for p in (src/'dist').glob('*.sha256'): copy(p,'checksums/'+p.name)
for tag in ['masked','stream','wbig12']:
    p=src/'managed'/tag
    for name in ['weird.toml','Cargo.toml','Cargo.lock','build.rs','src/main.rs','boards/diretta.toml']:
        copy(p/name,tag+'/project/'+name)
    for f in (p/'fabric').rglob('*'):
        if f.is_file(): copy(f,tag+'/project/fabric/'+str(f.relative_to(p/'fabric')))
    fabric,=(p/'target/weirdo/prototype').glob('fabric-*/fabric.bin')
    for name in ['fabric.bin','request.json','top.v','board.pcf','build.log']:
        copy(fabric.parent/name,tag+'/'+name)
    for name in ['app','app.bin']:
        copy(p/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release'/name,tag+'/'+name)
for p in (src/'hardware').rglob('*'):
    if p.is_file(): copy(p,'hardware/'+str(p.relative_to(src/'hardware')))
for name in ['wbig12-rounds.txt','wbig12-results.json']: copy(src/name,name)
for tag in json.loads((src/'cases.json').read_text()):
    p=old/'prepack'/tag
    for name in ['fabric.bin','request.json','top.v','board.pcf']:
        copy(p/name,'corpus/'+tag+'/'+name)
for p in Path('/tmp/ag32-mask-fix/stream-negative-artifacts').iterdir():
    copy(p,'negative/'+p.name)
negative,=Path('/tmp/ag32-mask-fix/stream/target/weirdo/prototype').glob('fabric-c0c0a06653433853/fabric.bin')
copy(negative,'negative/fabric.bin')
for name in ['stream-negative-round.txt','stream-negative-result.json','stream-negative-build.log','stream-negative-run.log']:
    copy(Path('/tmp/ag32-mask-fix')/name,'negative/'+name)
copy(Path('/tmp/ag32-mask-fix/check-stream-archive-final.py'),'stream-archive/check-stream-archive-final.py')
copy(Path('/tmp/ag32-mask-fix/stream-archive-final.log'),'stream-archive/build.log')
for p in Path('/tmp/ag32-mask-fix/stream-archive-final').rglob('*'):
    if p.is_file() and p.suffix in ['.json','.v','.pcf','.bin','.gz']:
        copy(p,'stream-archive/'+str(p.relative_to('/tmp/ag32-mask-fix/stream-archive-final')))
(dst/'.gitattributes').write_text('hardware/*/*.txt -text -diff\nwbig12-rounds.txt -text -diff\nnegative/*round.txt -text -diff\n')
print(dst)
