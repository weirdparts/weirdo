from pathlib import Path as _Path
_home = _Path.home()

from pathlib import Path
import os,subprocess,sys
root=Path('/tmp/ag32-ram-policy')
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_','WEIRDO_AG32_')) and k not in ['WEIRDO_SDK','YOSYS','YOSYS_DIR','WEIRD_AGRV2K_YOSYS','CARGO_TARGET_DIR']}
if sys.argv[1:2]==['--source']:
 sys.argv.pop(1)
 env['WEIRDO_AG32_FABRIC']=str(root/'engine')
 env['AG32_FABRIC_YOSYS']=str(_home) + '/.weirdo/toolchains/2026.12.10-r1/aarch64-apple-darwin/ag32-fabric/bin/ag32-fabric'
env['WEIRDO_AG32_PROBE_CFG']='ag32/agrv2k-tigard.cfg'
env['AG32_FABRIC_REPLAY_DIR']=str(root/'active-replay')
raise SystemExit(subprocess.run(['/tmp/ag32-release-1210-r1b/weirdo-tested']+sys.argv[1:],cwd=root/'project',env=env).returncode)
