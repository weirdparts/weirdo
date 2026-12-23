from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import subprocess, os, json, hashlib
s = Path('/tmp/ag32-parity-1209')
root = str(_repo)
results = {}
for name, target, yosys, glibc in json.loads((s/'package-jobs.json').read_text()):
    env = dict(os.environ, YOSYS_DIR='/tmp/ag32-next/'+yosys,
               CARGO_TARGET_DIR=str(_tools) + '/weirdo-place/target')
    if glibc: env['GLIBC'] = glibc
    with (s/('r2-repro-'+name+'.log')).open('w') as log:
        # Force recompilation of the engine, retaining dependency caches only.
        subprocess.run(['cargo','clean','--release','-p','weird-agrv2k','--target',target],
                       cwd=root, env=env, stdout=log, stderr=log, check=True)
        subprocess.run(['sh','scripts/package-ag32-fabric.sh',target,str(s/'dist-timing-r2-repro')],
                       cwd=root, env=env, stdout=log, stderr=log, check=True)
    archive = 'ag32-fabric-2026.12.09-r2-'+target+'.tar.xz'
    original = s/'dist-timing-r2'/archive
    rebuilt = s/'dist-timing-r2-repro'/archive
    a = hashlib.sha256(original.read_bytes()).hexdigest()
    b = hashlib.sha256(rebuilt.read_bytes()).hexdigest()
    assert a == b, (target, a, b)
    results[archive] = {'sha256':a, 'byte_identical':True, 'engine_recompiled':True}
    (s/'r2-reproducible.json').write_text(json.dumps(results, indent=2)+'\n')
    rebuilt.unlink()
    print(target, 'recompiled archive byte-identical', a, flush=True)
assert len(results) == 4
