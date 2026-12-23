from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

import gzip,hashlib,json,pathlib,shutil,subprocess
repo=_repo;work=pathlib.Path('/tmp/ag32-spatial-place');root=repo/'docs/internal/development/validation/ag32-spatial-spreading-2026-12-10'
def copy(src,dst):
 dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(src,dst)
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
for name in ('archive.py','links.log','unit-v2.log','build-v2.log','clippy-v2.log','fmt.log','docs.log','regressions-v2.log','parity-storage-recheck.log','cache-cleanup.json','feedback-provenance.json','prepare.py','check-live-feedback.py','replay-wbig12.py','load-spatial.py','restore-wbig12.log','restore-wbig12-rounds.txt','restore-results.json','emit.log'):
 copy(work/name,root/name)
for name in ('control','spatial','control-live','wbig12'):
 src=work/name;dst=root/name;dst.mkdir(exist_ok=True)
 for p in src.iterdir():
  if p.suffix=='.json' and p.name in ('routed.json','attempt.json'):
   (dst/(p.name+'.gz')).write_bytes(gzip.compress(p.read_bytes(),compresslevel=9,mtime=0))
  elif p.is_file():copy(p,dst/p.name)
for p in (work/'hardware').rglob('*'):
 if p.is_file():copy(p,root/p.relative_to(work))
copy(pathlib.Path('/tmp/ag32-release-1210-r1b/managed/wbig12/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin'),root/'restore-firmware.bin')
copy(pathlib.Path('/tmp/ag32-release-1210-r1b/managed/wbig12/src/main.rs'),root/'restore-main.rs')
for name,case in [('wbig10n','wbig10n-seed7'),('wbig12','wbig12-qualified-seed3')]:
 src=repo/'docs/internal/development/validation/ag32-feedback-2026-12-10/corpus'/case
 for file in ('top.v','board.pcf','request.json'):copy(src/file,root/'inputs'/name/file)
patch=subprocess.check_output(['git','diff','HEAD','--unified=0','--','crates/weird-agrv2k/src/build/ladder.rs','crates/weird-agrv2k/src/build/mod.rs','crates/weird-agrv2k/src/place/congestion.rs','crates/weird-agrv2k/src/place/heap.rs'],cwd=repo)
(root/'source.patch').write_bytes(patch)
images={}
for fixture in sorted((repo/'crates/weird-agrv2k/tests/fixtures/fabric').iterdir()):
 p=pathlib.Path('/tmp/ag32-auto-place/target/tmp')/('fabric-'+fixture.name)/'design/fabric.bin'
 actual=sha(p);expected=(fixture/'fabric.sha256').read_text().strip();assert actual==expected
 images[fixture.name]=actual
results={'parent_commit':subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip(),'source_patch_sha256':sha(root/'source.patch'),'patch_format':'git diff --unified=0; apply with git apply --unidiff-zero','golden_images':images,'baseline_binary_sha256':{p.name:sha(p) for p in (work/'baseline').iterdir()},'candidate_binary_sha256':{p.name:sha(p) for p in pathlib.Path('/tmp/ag32-auto-place/target/release').iterdir() if p.is_file() and p.name in ('ag32-fabric','agrv2k-pnr','agrv2k-bitgen','agrv2k-emit')},'inputs':{str(p.relative_to(root)):sha(p) for p in (root/'inputs').rglob('*') if p.is_file()},'parity':{'initial_passed':1232,'initial_storage_failures':4,'rechecked_passed':4,'total_cases_passed':1236},'hardware':{'spatial_image_rounds':10,'restored_wbig12_rounds':10,'bad':0},'commands':[
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --lib',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo build --release -p weird-agrv2k --bins',
'python3 /tmp/ag32-spatial-place/prepare.py',
'agrv2k-pnr --meta spatial/attempt.meta.json --write spatial/routed.json',
'agrv2k-bitgen spatial/routed.json spatial/fabric.bin --data crates/weird-agrv2k/data',
'python3 /tmp/ag32-spatial-place/check-live-feedback.py',
'python3 /tmp/ag32-spatial-place/replay-wbig12.py',
str(_tools) + '/venv/bin/python /tmp/ag32-spatial-place/load-spatial.py /tmp/ag32-spatial-place/spatial/fabric.bin wbig10n-seed7',
'python3 /tmp/ag32-release-1210-r1b/run-managed.py wbig12 run /tmp/ag32-release-1210-r1b/managed/wbig12/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app --no-monitor',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --test parity --test fabric_builds --bin agrv2k-pnr',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo test --release -p weird-agrv2k --test parity -- --exact front_build_ladder_e2e::lfsr_freeze_capture_builds_without_ownership_collision front_build_ladder_e2e::physical_pcf_combination_builds_fully_mapped front_build_ladder_e2e::physical_pcf_multilut_chain_maps_every_pip logic_io_logic::pnr_user_fixed_unreachable_output_bel_fails_placer_legality',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo clippy --release -p weird-agrv2k --all-targets -- -D warnings',
'CARGO_TARGET_DIR=/tmp/ag32-auto-place/target cargo fmt --all -- --check',
'scripts/check-docs.sh']}
(root/'results.json').write_text(json.dumps(results,indent=2)+'\n')
(root/'graph-files.json').write_text(json.dumps([{'file':str(p.relative_to(work/'devdb')),'bytes':p.stat().st_size,'sha256':sha(p)} for p in sorted((work/'devdb').rglob('*')) if p.is_file()],indent=2)+'\n')
entries=[{'file':str(p.relative_to(root)),'bytes':p.stat().st_size,'sha256':sha(p)} for p in sorted(root.rglob('*')) if p.is_file() and p.name!='manifest.json']
(root/'manifest.json').write_text(json.dumps(entries,indent=2)+'\n')
