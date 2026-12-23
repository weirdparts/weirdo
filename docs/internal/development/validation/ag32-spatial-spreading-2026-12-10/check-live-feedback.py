import pathlib,json,subprocess,os
root=pathlib.Path('/tmp/ag32-spatial-place');work=root/'control-live';work.mkdir(exist_ok=True)
state=json.loads((root/'control/attempt.meta.json').read_text());expected=state.pop('routing_feedback')
state['environment']['AGRV2K_ROUTING_HEAT']=str(work/'route-heat.json')
(work/'attempt.meta.json').write_text(json.dumps(state,indent=2)+'\n')
(work/'attempt.json').write_bytes((root/'control/attempt.json').read_bytes())
env={k:v for k,v in os.environ.items() if not k.startswith(('AGRV2K_','NPR_','NEXTPNR_'))}
with (work/'pnr.log').open('w') as log:p=subprocess.run(['/tmp/ag32-auto-place/target/release/agrv2k-pnr','--meta',str(work/'attempt.meta.json')],env=env,stdout=log,stderr=log)
assert p.returncode==1
actual=json.loads((work/'route-heat.json').read_text())
assert actual==expected,(actual['overuse'],expected['overuse'])
(work/'results.json').write_text(json.dumps({'returncode':p.returncode,'matches_reconstructed_feedback':True,'overuse':actual['overuse'],'tiles':len(actual['tile_overuse'])},indent=2)+'\n')
print('live router feedback matches all retained fields and reconstructed tile rows',flush=True)
