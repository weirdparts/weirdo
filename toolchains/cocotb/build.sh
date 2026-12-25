#!/bin/sh
# Collect the Python that runs cocotb testbenches in Weirdo:
#   toolchains/cocotb/build.sh
# writes cocotb.pack beside this script, a gzip of "path size" lines, a blank
# line and the files. `site` has cocotb and what it needs of pytest, which
# explains failed assertions. `later` goes to the end of Python's path.
#
# simulator.py takes the place of the part of cocotb that is compiled, whose
# other half is in toolchains/icarus. weirdo_bench.py runs a testbench. They
# are not in the pack. Needs curl, unzip and Python 3.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
HOST=https://files.pythonhosted.org/packages
mkdir -p "$WORK/pack/site" "$WORK/pack/later" "$WORK/cocotb"

get() {
    curl -fsSL "$HOST/$1" -o "$WORK/download"
    echo "$2  $WORK/download" | shasum -a 256 -c - >/dev/null
}
while read -r path sum; do
    get "$path" "$sum"
    unzip -q "$WORK/download" -d "$WORK/pack/site"
done <<END
51/39/1f5d8c8877a0fa327db959c19341d4be61660de1ab6b7391f9eb805bcd67/pytest-9.2.0-py3-none-any.whl 07acdcf88ec174f907dc01af70bf52d49b014bbab03faeeade31c96b18c2e588
56/43/4ca9e49d27a1fcf6bece6f6aec0ea46bb9112489b93d4b688fb415457bdb/iniconfig-2.3.1-py3-none-any.whl 9121e2c1fdb355232495be3194c8dfe87ccc2d5dee45947b78e68f499790d7a7
40/9e/2b38731e0fc536806f16490e1a12d7f0dc2a1235aa8cc07bcc75416a7daa/pluggy-1.7.0-py3-none-any.whl 7dd7b0d8832ba3cb632c306926ded123429211b83641b35dc5c41ad2d34f9bec
ba/7b/5504f91c9c2733f693d7759e50ede5d27119d4da7e5836c46d3b5ff81d56/packaging-26.4-py3-none-any.whl 81383611a09c1bc0b08b76e0fd5829d7c6824c65b27a6aee339da133f4233ea2
END

get source/c/cocotb/cocotb-2.1.0.tar.gz db9761f947dedf0f264dc1e7ef632e0f0b1d0eab26a4e6bbd4ca97ee46cb6da4
tar xzf "$WORK/download" -C "$WORK/cocotb" --strip-components 1
cd "$WORK/pack/site"
for package in cocotb cocotb_tools pygpi; do cp -R "$WORK/cocotb/src/$package" .; done
# cocotb looks up its own version.
mkdir cocotb-2.1.0.dist-info
cp "$WORK/cocotb/PKG-INFO" cocotb-2.1.0.dist-info/METADATA
cp "$WORK/cocotb/LICENSE" cocotb-2.1.0.dist-info/LICENSE
rm -rf cocotb/share cocotb/simulator.pyi cocotb_tools/_vendor cocotb_tools/makefiles
rm -f ./*.dist-info/RECORD ./*.dist-info/WHEEL
cp -R "$HERE/pygments" "$WORK/pack/later/"
find "$WORK/pack" -name __pycache__ -prune -exec rm -r {} +

python3 -I - "$WORK/pack" "$HERE/cocotb.pack" <<'END'
import gzip, pathlib, sys
root, out = map(pathlib.Path, sys.argv[1:])
files = sorted((p.relative_to(root).as_posix(), p.read_bytes()) for p in root.rglob("*") if p.is_file())
head = "".join(f"{path} {len(data)}\n" for path, data in files) + "\n"
out.write_bytes(gzip.compress(head.encode() + b"".join(data for _, data in files), 9, mtime=0))
END
