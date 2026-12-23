"""Install qualified release digests in the CLI after all four host checks."""
from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]

from pathlib import Path
import hashlib,json,re
root=_repo
release=Path('/tmp/ag32-release-1210');results=json.loads((release/'qualification.json').read_text())
assert set(results)=={'aarch64-apple-darwin','x86_64-apple-darwin','x86_64-unknown-linux-gnu','aarch64-unknown-linux-gnu'}
base=root/'crates/weirdo/src/toolchain';source=base/'2026.12.09-r2.toml'
s=source.read_text().replace('version = "2026.12.09-r2"','version = "2026.12.10"',1).replace('ag32-fabric-2026.12.09-r2','ag32-fabric-2026.12.10')
for host,result in results.items():
 archive=release/'dist'/result['archive'];sha=hashlib.sha256(archive.read_bytes()).hexdigest();assert sha==result['archive_sha256'] and result['byte_identical_rebuild'] and len(result['images'])==3
 pattern=r'(\[hosts\.'+re.escape(host)+r'\.ag32-fabric\]\nurl = "[^"\n]+"\nsha256 = ")[0-9a-f]+(")'
 s,n=re.subn(pattern,lambda m:m[1]+sha+m[2],s);assert n==1,host
assert not (base/'2026.12.10.toml').exists(),'new manifest already exists; inspect before regenerating'
(base/'2026.12.10.toml').write_text(s)
p=base/'mod.rs';s=p.read_text();old='const AG32_RELEASE: &str = include_str!("2026.12.09-r2.toml");';assert old in s;s=s.replace(old,'const AG32_2026_12_09_R2: &str = include_str!("2026.12.09-r2.toml");\nconst AG32_RELEASE: &str = include_str!("2026.12.10.toml");')
s=s.replace('"2026.12.09-r2" => AG32_RELEASE,','"2026.12.09-r2" => AG32_2026_12_09_R2,\n            "2026.12.10" => AG32_RELEASE,')
s=s.replace('2026.12.09-r1, 2026.12.09-r2",','2026.12.09-r1, 2026.12.09-r2, 2026.12.10",').replace('assert_eq!(ag32.version, "2026.12.09-r2");','assert_eq!(ag32.version, "2026.12.10");')
p.write_text(s)
p=root/'crates/weirdo/src/init.rs';s=p.read_text();assert '2026.12.09-r2' in s;s=s.replace('2026.12.09-r2','2026.12.10');p.write_text(s)
p=root/'boards/diretta/README.md';s=p.read_text().replace('version = "2026.12.09-r2"','version = "2026.12.10"');p.write_text(s)
print('Integrated four qualified digests; old R2 manifest retained unchanged')
