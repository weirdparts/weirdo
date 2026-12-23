#!/bin/sh
# Build and pack the AG32 fabric toolchain release for one host:
#   scripts/package-ag32-fabric.sh <rust host target> <output directory>
# writes ag32-fabric-<version>-<target>.tar.xz and its .sha256.
# With GLIBC set (e.g. 2.28), a Linux target is linked by cargo-zigbuild
# against that glibc, so the binary runs on that release and later.
# Yosys is linked in: toolchains/yosys/build.sh builds it into YOSYS_DIR
# (default target/yosys-<target>) unless that already holds a build.
set -eu
export TZ=UTC

TARGET=$1
OUT=$2
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
CRATE="$ROOT/crates/weird-agrv2k"
VERSION=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";$/\1/p' "$CRATE/src/lib.rs")
[ -n "$VERSION" ] || { echo "no VERSION in $CRATE/src/lib.rs" >&2; exit 1; }
NAME="ag32-fabric-$VERSION-$TARGET"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

YOSYS_DIR=${YOSYS_DIR:-$CARGO_TARGET_DIR/yosys-$TARGET}
# A partially evicted cache can contain working static libraries and empty
# runtime directories. Such an archive links and starts but cannot synthesize.
for required in lib/libweird_yosys.a lib/libyosys-abc.a lib/libfmt.a lib/libtcl8.6.a lib/libz.a \
    share/yosys/techmap.v share/tcl8.6/init.tcl share/licenses/yosys-COPYING \
    share/licenses/abc-copyright.txt share/licenses/tcl-license.terms share/licenses/zlib-LICENSE; do
    if [ ! -s "$YOSYS_DIR/$required" ]; then
        sh "$ROOT/toolchains/yosys/build.sh" "$TARGET" "$YOSYS_DIR"
        break
    fi
done
export WEIRD_AGRV2K_YOSYS="$YOSYS_DIR"

if [ -n "${GLIBC:-}" ]; then
    set -- zigbuild --target "$TARGET.$GLIBC"
else
    set -- build --target "$TARGET"
fi
# No build paths in the binary.
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$ROOT=/weirdo"
# From the repository, so rustup selects its pinned toolchain.
(cd "$ROOT" && CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=true MACOSX_DEPLOYMENT_TARGET=13.0 cargo "$@" \
    --locked --release --bin ag32-fabric --features yosys --manifest-path "$CRATE/Cargo.toml")

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/$NAME/bin" "$OUT"
cp "$CARGO_TARGET_DIR/$TARGET/release/ag32-fabric" "$STAGE/$NAME/bin/"
cp -R "$CRATE/data" "$STAGE/$NAME/data"
mkdir -p "$STAGE/$NAME/share"
cp -R "$YOSYS_DIR/share/yosys" "$YOSYS_DIR/share/tcl8.6" "$YOSYS_DIR/share/licenses" "$STAGE/$NAME/share/"
cp "$ROOT/LICENSE-MIT" "$ROOT/LICENSE-APACHE" "$STAGE/$NAME/"
OUT=$(CDPATH= cd -- "$OUT" && pwd)
(cd "$STAGE" && find "$NAME" -exec touch -h -t "$(echo "${VERSION%%-*}" | tr -d .)0000" {} + &&
    find "$NAME" -print | LC_ALL=C sort > files &&
    if tar --version | grep -q GNU; then owner="--owner=0 --group=0 --numeric-owner"; else owner="--uid 0 --gid 0"; fi &&
    COPYFILE_DISABLE=1 tar -cf - --no-recursion --no-xattrs --no-acls $owner -T files | xz -9 -T0 > "$OUT/$NAME.tar.xz")
(cd "$OUT" && { shasum -a 256 "$NAME.tar.xz" 2>/dev/null || sha256sum "$NAME.tar.xz"; } > "$NAME.tar.xz.sha256")
cat "$OUT/$NAME.tar.xz.sha256"
