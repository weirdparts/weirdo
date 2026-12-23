from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import shutil, subprocess, os, re
s = Path('/tmp/ag32-parity-1209')
env = {k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_', 'AG32_FABRIC_', 'NPR_', 'WEIRDO_AG32_'))}
cli = s/'weirdo-r2'
sdk = s/'sdk-r2'
subprocess.run([str(cli), 'init', str(sdk), '--board', 'diretta', '--runtime', 'rust'], env=env, check=True)
assert 'version = "2026.12.09-r2"' in (sdk/'weird.toml').read_text()
cases = [(name, s/name) for name in ['timing-base', 'timing-multi', 'timing-false']]
cases += [(name, _tools / 'projects'/name) for name in ['wbig12', 'wsplit', 'wpwf']]
for name, source in cases:
    dest = s/'managed-r2'/name
    for p in source.rglob('*'):
        rel = p.relative_to(source)
        if p.is_file() and rel.parts[0] in ['Cargo.toml','Cargo.lock','build.rs','weird.toml','boards','src','fabric']:
            (dest/rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(p, dest/rel)
    p = dest/'weird.toml'
    text = re.sub(r'(?m)^version = "2026[^"]+"$', 'version = "2026.12.09-r2"', p.read_text(), count=1)
    p.write_text(text)
    shutil.copytree(sdk/'vendor', dest/'vendor')
print('Prepared six fresh R2 projects from the newly generated SDK')
