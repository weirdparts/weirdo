from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

import argparse,gzip,hashlib,json,os,pathlib,re,subprocess,time
parser=argparse.ArgumentParser();parser.add_argument('case',choices=['control','timed','wbig12']);args=parser.parse_args()
repo=_repo;root=pathlib.Path('/tmp/ag32-timing-compact');out=root/args.case;out.mkdir(exist_ok=True)
previous=repo/'docs/internal/development/validation/ag32-spatial-spreading-2026-12-10'
source=previous/('wbig12' if args.case=='wbig12' else 'spatial')
state=json.loads((source/'attempt.meta.json').read_text())
state['environment']['AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT']=str(root/'native-enable.json')
if args.case!='wbig12':state['environment']['AGRV2K_TILE_COMPACT_TIMING']='1' if args.case=='timed' else '0'
(out/'attempt.meta.json').write_text(json.dumps(state,indent=2)+'\n');(out/'attempt.json').write_bytes(gzip.decompress((source/'attempt.json.gz').read_bytes()))
binpath=root/'baseline' if args.case=='control' else pathlib.Path('/tmp/ag32-auto-place/target/release')
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','NPR_','NEXTPNR_'))}
started=time.monotonic()
with (out/'pnr.log').open('w') as log:p=subprocess.run([str(binpath/'agrv2k-pnr'),'--meta',str(out/'attempt.meta.json'),'--write',str(out/'routed.json')],env=env,stdout=log,stderr=log)
results={'returncode':p.returncode,'seconds':round(time.monotonic()-started,3),'pnr_sha256':hashlib.sha256((binpath/'agrv2k-pnr').read_bytes()).hexdigest()}
(out/'results.json').write_text(json.dumps(results,indent=2)+'\n')
if p.returncode==0:
 env.update(state['environment'])
 with (out/'bitgen.log').open('w') as log:p=subprocess.run([str(binpath/'agrv2k-bitgen'),str(out/'routed.json'),str(out/'fabric.bin'),'--data',str(repo/'crates/weird-agrv2k/data')],env=env,stdout=log,stderr=log)
 assert p.returncode==0
 results['fabric_sha256']=hashlib.sha256((out/'fabric.bin').read_bytes()).hexdigest()
 if args.case=='control':assert results['fabric_sha256']=='a2859387f6946a5874bf2b848aaa09252e66f604c57ab013065d6f52c9aebaef'
 if args.case=='wbig12':assert results['fabric_sha256']=='52363c2eca47f36c84e64c40223fb3c0fdadbafa5d7e22f41e3a01862ce4a3ff'
(out/'results.json').write_text(json.dumps(results,indent=2)+'\n');print(results,flush=True)
