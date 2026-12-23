from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import hashlib,json,subprocess
root=Path('/tmp/ag32-release-1210-r2');repo=_repo;tag='ag32-fabric-2026.12.10-r2';source=subprocess.check_output(['git','rev-parse','1228dfb'],cwd=repo,text=True).strip();(root/'engine-commit.txt').write_text(source+'\n')
q=json.loads((root/'qualification.json').read_text());binary=json.loads((root/'binary-checks.json').read_text());assert len(q)==len(binary)==4
for host,r in q.items():
 assert r['engine_recompiled']and r['byte_identical_rebuild']and len(r['images'])==7
 assert hashlib.sha256((root/'dist'/r['archive']).read_bytes()).hexdigest()==r['archive_sha256']
 assert binary[host]['version']=='ag32-fabric 2026.12.10-r2'
notes='''AG32 fabric 2026.12.10-r2 corrects full-word RAM read-during-write behavior. R1 advertised write-first and no-change to Yosys but silently emitted read-first for both. R2 implements the logical policies at the same read edge with forwarding/hold logic around native read-first RAM. Native write-through bits remain unqualified.

The qualified profile is Diretta Q32, X13Y4, x18 Port A, HSE8 and 10 MHz. Each corrected CPU probe passes 552960 comparisons; each policy passes 30000000 cycle comparisons, including consecutive writes. A wrong-oracle control detects all ten million injected errors. Port-B hardware writes, startup contents and cross-port collisions remain unqualified.

This release also packages source-engine automatic RAM placement, spatial spreading and timing-aware compaction. It preserves the original twelve-lane cycle contract. These retry heuristics are not a general build-speed or Fmax guarantee.

All four host engines are recompiled twice after cleaning the engine crate, with byte-identical archives. Each archive's bundled Yosys regenerates seven qualified reference images. Mac x86-64 executes under Rosetta, and both Linux architectures execute in Ubuntu 24.04 containers. Linux requires glibc 2.28 or later. The current PR #1 CLI recognizes R2 and uses it in new Diretta projects; older projects need their explicit pin updated with that CLI.

This is an experimental prerelease. Existing release assets and manifests stay immutable, and GitHub Latest remains unchanged. AG32 Embassy, Arduino and MicroPython adapters remain unavailable. Package-wide electrical and PVT qualification is limited by the available Q32 bench.

Source and hardware record: https://github.com/weirdparts/weirdo/blob/ag32-diretta-bench/docs/internal/development/validation/ag32-read-policies-2026-12-10/README.md

SHA-256 archive digests:\n\n'''
notes+=''.join('- `'+r['archive']+'`: `'+r['archive_sha256']+'`\n'for host,r in q.items());(root/'release-notes.md').write_text(notes)
def run(args):return subprocess.run(args,cwd=repo,check=True,capture_output=True,text=True)
if subprocess.run(['git','show-ref','--verify','--quiet','refs/tags/'+tag],cwd=repo).returncode:
 run(['git','tag','-a',tag,source,'-m','AG32 fabric R2: corrected logical RAM policies and current placement retries'])
else:assert run(['git','rev-parse',tag+'^{}']).stdout.strip()==source
run(['git','push','origin',tag])
assets=sorted((root/'dist').iterdir());assert len(assets)==8
run(['gh','release','create',tag]+[str(p)for p in assets]+['--repo','weirdparts/weirdo','--verify-tag','--title','AG32 fabric 2026.12.10-r2','--notes-file',str(root/'release-notes.md'),'--prerelease','--latest=false'])
data=json.loads(run(['gh','api','repos/weirdparts/weirdo/releases/tags/'+tag]).stdout);(root/'published-api.json').write_text(json.dumps(data,indent=2)+'\n');assert data['prerelease'] and len(data['assets'])==8
verified=[]
for p in assets:
 sha=hashlib.sha256(p.read_bytes()).hexdigest();a,=[a for a in data['assets']if a['name']==p.name];assert a['size']==p.stat().st_size and a['digest']=='sha256:'+sha,a
 verified.append({'name':p.name,'bytes':p.stat().st_size,'sha256':sha,'github_digest':a['digest']})
(root/'published-verified.json').write_text(json.dumps(verified,indent=2)+'\n')
r1=json.loads((root/'r1-release-before.json').read_text());(root/'r1-release-after.md').write_text(r1['body'].rstrip()+'''\n\nKnown issue corrected by 2026.12.10-r2: full-word write-first and no-change inference silently maps to native read-first behavior in this R1 release. The read-first baseline is unaffected. Use the current PR #1 CLI and update the project's explicit toolchain pin to 2026.12.10-r2 for corrected logical policies. See the [R2 release](https://github.com/weirdparts/weirdo/releases/tag/ag32-fabric-2026.12.10-r2) for the qualified profile and evidence. R1 assets remain unchanged.\n''')
run(['gh','release','edit','ag32-fabric-2026.12.10-r1','--repo','weirdparts/weirdo','--notes-file',str(root/'r1-release-after.md')])
latest=json.loads(run(['gh','api','repos/weirdparts/weirdo/releases/latest']).stdout);(root/'latest-after.json').write_text(json.dumps({'tag_name':latest['tag_name'],'prerelease':latest['prerelease']},indent=2)+'\n');assert latest['tag_name']==json.loads((root/'latest-before.json').read_text())['tag_name']
print('PASS: R2 published; all eight server asset digests/sizes match; R1 issue annotated; Latest unchanged')
