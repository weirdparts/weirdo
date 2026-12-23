from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

import gzip,hashlib,json,pathlib,shutil,subprocess
repo=_repo;work=pathlib.Path('/tmp/ag32-timing-compact');root=repo/'docs/internal/development/validation/ag32-timing-compaction-2026-12-10'
def copy(src,dst):
 dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(src,dst)
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
for n in ('archive.py','replay.py','load-timed.py','check-restored.py','unit-v1.log','build-v1.log','clippy-v1.log','goldens-v1.log','parity-v1.log','fmt.log','docs.log','links.log','cache-cleanup.json','restore-wbig12.log','restore-wbig12-rounds.txt','restore-results.json','restore-check.log'):
 copy(work/n,root/n)
for name in ('control','timed','wbig12'):
 src=work/name;dst=root/name;dst.mkdir(exist_ok=True)
 for p in src.iterdir():
  if p.is_file() and p.name in ('routed.json','attempt.json'):(dst/(p.name+'.gz')).write_bytes(gzip.compress(p.read_bytes(),compresslevel=9,mtime=0))
  elif p.is_file():copy(p,dst/p.name)
for p in (work/'hardware').rglob('*'):
 if p.is_file():copy(p,root/p.relative_to(work))
managed=pathlib.Path('/tmp/ag32-release-1210-r1b/managed/wbig12')
copy(managed/'target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin',root/'restore-firmware.bin')
copy(managed/'src/main.rs',root/'restore-main.rs')
previous=repo/'docs/internal/development/validation/ag32-spatial-spreading-2026-12-10'
for p in (previous/'inputs').rglob('*'):
 if p.is_file():copy(p,root/p.relative_to(previous))
for entry in json.loads((previous/'graph-files.json').read_text()):
 p=pathlib.Path('/tmp/ag32-spatial-place/devdb')/entry['file'];assert p.stat().st_size==entry['bytes'] and sha(p)==entry['sha256']
copy(previous/'graph-files.json',root/'graph-files.json')
files=['crates/weird-agrv2k/src/agrv2k/arch_api.rs','crates/weird-agrv2k/src/agrv2k/flow.rs','crates/weird-agrv2k/src/build/mod.rs','crates/weird-agrv2k/src/place/mod.rs','crates/weird-agrv2k/src/place/tests.rs','crates/weird-agrv2k/tests/parity/agrv2k_b_control.rs']
patch=subprocess.check_output(['git','diff','HEAD','--unified=0','--']+files,cwd=repo);(root/'source.patch').write_bytes(patch)
images={}
for fixture in sorted((repo/'crates/weird-agrv2k/tests/fixtures/fabric').iterdir()):
 p=pathlib.Path('/tmp/ag32-auto-place/target/tmp')/('fabric-'+fixture.name)/'design/fabric.bin';actual=sha(p);assert actual==(fixture/'fabric.sha256').read_text().strip();images[fixture.name]=actual
results={'parent_commit':subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip(),'source_patch_sha256':sha(root/'source.patch'),'patch_format':'git diff --unified=0; apply with git apply --unidiff-zero','golden_images':images,'baseline_binary_sha256':{p.name:sha(p) for p in (work/'baseline').iterdir()},'candidate_binary_sha256':{p.name:sha(p) for p in pathlib.Path('/tmp/ag32-auto-place/target/release').iterdir() if p.is_file() and p.name in ('ag32-fabric','agrv2k-pnr','agrv2k-bitgen','agrv2k-emit')},'weighted_cost':{'initial':92814,'final':92790,'rejected_candidates':574,'fixed_criticalities':True},'tests':{'unit_passed':132,'unit_ignored':5,'parity_passed':1239,'goldens_passed':7,'replay_binary_passed':1},'commands':[
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --lib',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo build --release -p weird-agrv2k --bins',
'python3 /tmp/ag32-timing-compact/replay.py control',
'python3 /tmp/ag32-timing-compact/replay.py timed',
'python3 /tmp/ag32-timing-compact/replay.py wbig12',
str(_tools) + '/venv/bin/python /tmp/ag32-timing-compact/load-timed.py /tmp/ag32-timing-compact/timed/fabric.bin wbig10n-seed7',
'python3 /tmp/ag32-release-1210-r1b/run-managed.py wbig12 run /tmp/ag32-release-1210-r1b/managed/wbig12/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app --no-monitor',
str(_tools) + '/venv/bin/python /tmp/ag32-timing-compact/check-restored.py',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --test fabric_builds --bin agrv2k-pnr',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --test parity',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo clippy --release -p weird-agrv2k --all-targets -- -D warnings',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo fmt --all -- --check',
'scripts/check-docs.sh']}
(root/'results.json').write_text(json.dumps(results,indent=2)+'\n')
entries=[{'file':str(p.relative_to(root)),'bytes':p.stat().st_size,'sha256':sha(p)} for p in sorted(root.rglob('*')) if p.is_file() and p.name!='manifest.json']
(root/'manifest.json').write_text(json.dumps(entries,indent=2)+'\n')
