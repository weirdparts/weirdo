from pathlib import Path
import os,subprocess,sys
root=Path('/tmp/ag32-word16');project=sys.argv[1];assert project in ['cpu','cycle','negative','cpu20','cycle20']
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','AG32_FABRIC_','NPR_','NEXTPNR_','WEIRDO_AG32_')) and k not in ['WEIRDO_SDK','YOSYS','YOSYS_DIR','WEIRD_AGRV2K_YOSYS','CARGO_TARGET_DIR']}
env['WEIRDO_AG32_PROBE_CFG']='ag32/agrv2k-tigard.cfg'
raise SystemExit(subprocess.run(['/tmp/ag32-release-1210-r1b/weirdo-tested']+sys.argv[2:],cwd=root/project,env=env).returncode)
