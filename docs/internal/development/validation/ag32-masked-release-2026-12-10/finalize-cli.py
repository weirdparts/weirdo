from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import json,hashlib,re
repo=_repo;out=Path('/tmp/ag32-release-1210-r1b');v=json.loads((out/'qualification.json').read_text())
assert len(v)==4
folder=repo/'crates/weirdo/src/toolchain';s=(folder/'2026.12.10.toml').read_text().replace('version = "2026.12.10"','version = "2026.12.10-r1"',1).replace('ag32-fabric-2026.12.10','ag32-fabric-2026.12.10-r1')
for host,r in v.items():
 assert r['engine_recompiled'] and r['byte_identical_rebuild'] and len(r['images'])==5
 assert hashlib.sha256((out/'dist'/r['archive']).read_bytes()).hexdigest()==r['archive_sha256']
 p=r'(\[hosts\.'+re.escape(host)+r'\.ag32-fabric\]\nurl = "[^"\n]+"\nsha256 = ")[0-9a-f]+(")';s,n=re.subn(p,lambda m:m[1]+r['archive_sha256']+m[2],s);assert n==1
assert not (folder/'2026.12.10-r1.toml').exists()
(folder/'2026.12.10-r1.toml').write_text(s)
p=folder/'mod.rs';s=p.read_text();old='const AG32_RELEASE: &str = include_str!("2026.12.10.toml");';assert old in s;s=s.replace(old,'const AG32_2026_12_10: &str = include_str!("2026.12.10.toml");\nconst AG32_RELEASE: &str = include_str!("2026.12.10-r1.toml");').replace('"2026.12.10" => AG32_RELEASE,','"2026.12.10" => AG32_2026_12_10,\n            "2026.12.10-r1" => AG32_RELEASE,').replace('2026.12.09-r2, 2026.12.10",','2026.12.09-r2, 2026.12.10, 2026.12.10-r1",').replace('assert_eq!(ag32.version, "2026.12.10");','assert_eq!(ag32.version, "2026.12.10-r1");');p.write_text(s)
p=repo/'crates/weirdo/src/init.rs';p.write_text(p.read_text().replace('2026.12.10','2026.12.10-r1'))
p=repo/'boards/diretta/README.md';p.write_text(p.read_text().replace('version = "2026.12.10"','version = "2026.12.10-r1"'))
print('Integrated five-image-qualified host digests; previous manifests preserved')
