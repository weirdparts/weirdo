from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import json,hashlib,re,subprocess
repo=_repo;out=Path('/tmp/ag32-release-1210-r2');v=json.loads((out/'qualification.json').read_text());assert len(v)==4
folder=repo/'crates/weirdo/src/toolchain';s=(folder/'2026.12.10-r1.toml').read_text().replace('version = "2026.12.10-r1"','version = "2026.12.10-r2"',1).replace('ag32-fabric-2026.12.10-r1','ag32-fabric-2026.12.10-r2')
for host,r in v.items():
 assert r['engine_recompiled'] and r['byte_identical_rebuild'] and len(r['images'])==7
 assert hashlib.sha256((out/'dist'/r['archive']).read_bytes()).hexdigest()==r['archive_sha256']
 pattern=r'(\[hosts\.'+re.escape(host)+r'\.ag32-fabric\]\nurl = "[^"\n]+"\nsha256 = ")[0-9a-f]+(")'
 s,n=re.subn(pattern,lambda m:m[1]+r['archive_sha256']+m[2],s);assert n==1
assert not (folder/'2026.12.10-r2.toml').exists();(folder/'2026.12.10-r2.toml').write_text(s)
p=folder/'mod.rs';s=p.read_text().replace('const AG32_RELEASE: &str = include_str!("2026.12.10-r1.toml");','const AG32_2026_12_10_R1: &str = include_str!("2026.12.10-r1.toml");\nconst AG32_RELEASE: &str = include_str!("2026.12.10-r2.toml");').replace('"2026.12.10-r1" => AG32_RELEASE,','"2026.12.10-r1" => AG32_2026_12_10_R1,\n            "2026.12.10-r2" => AG32_RELEASE,').replace('2026.12.10, 2026.12.10-r1",','2026.12.10, 2026.12.10-r1, 2026.12.10-r2",').replace('assert_eq!(ag32.version, "2026.12.10-r1");','assert_eq!(ag32.version, "2026.12.10-r2");');p.write_text(s)
p=repo/'crates/weirdo/src/init.rs';p.write_text(p.read_text().replace('2026.12.10-r1','2026.12.10-r2'))
p=repo/'boards/diretta/README.md';p.write_text(p.read_text().replace('version = "2026.12.10-r1"','version = "2026.12.10-r2"'))
for old in folder.glob('2026*.toml'):
 if old.name!='2026.12.10-r2.toml':assert old.read_bytes()==subprocess.check_output(['git','show','HEAD:'+str(old.relative_to(repo))],cwd=repo)
print('PASS: integrated seven-image-qualified R2 digests; every prior manifest remains byte-identical')
