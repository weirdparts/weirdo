#!/bin/sh
# Build and pack the AG32 OpenOCD for one host:
#   toolchains/ag32-openocd/build.sh <rust host target> <output directory>
# writes ag32-openocd-<version>-<target>.tar.xz and its .sha256, and
# ag32-openocd-<version>-source.tar.xz (the exact source built, for the GPL).
#
# OpenOCD is change 9590 of review.openocd.org (RISC-V debug module access
# through an ADIv5 DAP, by Tomas Vanek) at its pinned commit, with patches/.
# libusb and hidapi are built from pinned releases and linked statically, so
# the binary needs only the host's system libraries. With GLIBC set (e.g.
# 2.28), a Linux target is compiled by zig against that glibc.
set -eu

TARGET=$1
OUT=$2
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
VERSION=$(cat "$HERE/VERSION")
NAME="ag32-openocd-$VERSION-$TARGET"

OPENOCD_REPOSITORY=https://review.openocd.org/openocd
OPENOCD_REF=refs/changes/90/9590/2
OPENOCD_COMMIT=9aa0f9765801e06ad79775ee0dde95de9a2a0a66
LIBUSB_URL=https://github.com/libusb/libusb/releases/download/v1.0.27/libusb-1.0.27.tar.bz2
LIBUSB_SHA256=ffaa41d741a8a3bee244ac8e54a72ea05bf2879663c098c82fc5757853441575
HIDAPI_URL=https://github.com/libusb/hidapi/archive/refs/tags/hidapi-0.14.0.tar.gz
HIDAPI_SHA256=a5714234abe6e1f53647dd8cba7d69f65f71c558b7896ed218864ffcf405bcbd

WORK=$(CDPATH= cd -- "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"
OUT=$(CDPATH= cd -- "$OUT" && pwd)
DEPS="$WORK/deps"
PREFIX="$WORK/$NAME"
JOBS=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)
export SOURCE_DATE_EPOCH=1796601600 TZ=UTC LC_ALL=C ZERO_AR_DATE=1
# Reproducible: no build paths in the binary. OpenOCD finds its scripts
# relative to itself; the configured prefix is only a fallback.
export CFLAGS="-O2 -ffile-prefix-map=$WORK=/build"

install_target=install-strip
case "$TARGET" in
*-apple-darwin)
    arch=${TARGET%%-*}
    [ "$arch" = aarch64 ] && arch=arm64
    export CC="cc -arch $arch" MACOSX_DEPLOYMENT_TARGET=13.0
    # libusb's pkg-config file leaves out the framework its kernel-driver
    # detach uses.
    OPENOCD_LIBS="-framework Security"
    HOST="${TARGET%%-*}-apple-darwin"
    ;;
*-unknown-linux-gnu)
    if [ -n "${GLIBC:-}" ]; then
        # configure adds its own --target, which zig would read as the glibc.
        mkdir -p "$WORK/bin"
        printf '#!/bin/sh\nfor a; do shift; case "$a" in --target=*) ;; *) set -- "$@" "$a" ;; esac; done\nexec zig cc -target %s "$@"\n' \
            "${TARGET%%-*}-linux-gnu.$GLIBC" >"$WORK/bin/cc"
        chmod +x "$WORK/bin/cc"
        # The linker strips. Native strip cannot read the cross-target executable.
        install_target=install
        export CC="$WORK/bin/cc" AR="zig ar" RANLIB="zig ranlib" LDFLAGS="-s"
    fi
    HOST="${TARGET%%-*}-linux-gnu"
    ;;
*) echo "unsupported target $TARGET" >&2; exit 1 ;;
esac
CONFIGURE_HOST="--host=$HOST"
: "${OPENOCD_LIBS:=}"

# pack <directory> <name> <archive>: a reproducible tar.xz of directory/name.
pack() {
    (cd "$1" && find "$2" -exec touch -h -t "$(echo "$VERSION" | tr -d .)0000" {} + &&
        find "$2" -print | LC_ALL=C sort >"$WORK/files" &&
        if tar --version | grep -q GNU; then owner="--owner=0 --group=0 --numeric-owner"; else owner="--uid 0 --gid 0"; fi &&
        COPYFILE_DISABLE=1 tar -cf - --no-recursion --no-xattrs --no-acls $owner -T "$WORK/files" | xz -9 -T0 >"$3")
}

fetch() {
    curl -fsSL --retry 3 -o "$WORK/$2" "$1"
    echo "$3  $WORK/$2" | { shasum -a 256 -c - 2>/dev/null || sha256sum -c -; } >/dev/null
}

# libusb, without udev on Linux (device discovery by scanning /dev/bus/usb).
fetch "$LIBUSB_URL" libusb.tar.bz2 "$LIBUSB_SHA256"
mkdir "$WORK/libusb" && tar -xjf "$WORK/libusb.tar.bz2" -C "$WORK/libusb" --strip-components 1
(cd "$WORK/libusb" &&
    ./configure -q $CONFIGURE_HOST --prefix="$DEPS" --disable-shared --enable-static --disable-udev &&
    make -j"$JOBS" >/dev/null && make install >/dev/null)

# hidapi (CMSIS-DAP v1 probes are HID devices): one source file per backend,
# IOKit on macOS and libusb on Linux.
fetch "$HIDAPI_URL" hidapi.tar.gz "$HIDAPI_SHA256"
mkdir "$WORK/hidapi" && tar -xzf "$WORK/hidapi.tar.gz" -C "$WORK/hidapi" --strip-components 1
mkdir -p "$DEPS/include/hidapi"
cp "$WORK/hidapi/hidapi/hidapi.h" "$DEPS/include/hidapi/"
case "$TARGET" in
*-apple-darwin)
    $CC $CFLAGS -c "$WORK/hidapi/mac/hid.c" -I"$WORK/hidapi/hidapi" -o "$WORK/hid.o"
    hid_libs="-framework IOKit -framework CoreFoundation -framework AppKit"
    hid_requires=
    ;;
*)
    $CC $CFLAGS -c "$WORK/hidapi/libusb/hid.c" -I"$WORK/hidapi/hidapi" -I"$DEPS/include/libusb-1.0" -pthread -o "$WORK/hid.o"
    hid_libs=-pthread
    hid_requires=libusb-1.0
    ;;
esac
${AR:-ar} rcs "$DEPS/lib/libhidapi.a" "$WORK/hid.o"
printf 'Name: hidapi\nDescription: hidapi\nVersion: 0.14.0\nRequires.private: %s\nLibs: -L%s/lib -lhidapi %s\nCflags: -I%s/include/hidapi\n' \
    "$hid_requires" "$DEPS" "$hid_libs" "$DEPS" >"$DEPS/lib/pkgconfig/hidapi.pc"

# OpenOCD.
git init -q "$WORK/openocd"
(cd "$WORK/openocd" &&
    git fetch -q --depth 1 "$OPENOCD_REPOSITORY" "$OPENOCD_REF" &&
    test "$(git rev-parse FETCH_HEAD)" = "$OPENOCD_COMMIT" &&
    git checkout -q FETCH_HEAD &&
    for patch in "$HERE"/patches/*.patch; do git apply --whitespace=nowarn "$patch"; done &&
    git submodule -q update --init --depth 1 jimtcl)
mkdir "$WORK/source"
(cd "$WORK" && tar -cf - --exclude .git openocd | tar -xf - -C source)
pack "$WORK/source" openocd "$OUT/ag32-openocd-$VERSION-source.tar.xz"
(cd "$WORK/openocd" && ./bootstrap nosubmodule >/dev/null 2>&1 &&
    PKG_CONFIG="pkg-config --static" PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig" LIBS="$OPENOCD_LIBS" \
        ./configure -q $CONFIGURE_HOST --prefix=/opt/ag32-openocd \
        --enable-internal-jimtcl --disable-jlink --disable-internal-libjaylink \
        --enable-ftdi --enable-cmsis-dap --enable-cmsis-dap-v2 \
        --disable-capstone --disable-linuxgpiod --disable-werror \
        --disable-doxygen-html --disable-doxygen-pdf &&
    make -j"$JOBS" >/dev/null && make "$install_target" DESTDIR="$WORK/stage" >/dev/null)
mv "$WORK/stage/opt/ag32-openocd" "$PREFIX"

mkdir -p "$PREFIX/share/openocd/scripts/ag32" "$PREFIX/share/licenses"
cp "$HERE/agrv2k.cfg" "$HERE/agrv2k-tigard.cfg" "$PREFIX/share/openocd/scripts/ag32/"
cp "$WORK/openocd/COPYING" "$PREFIX/share/licenses/openocd-COPYING"
cp "$WORK/libusb/COPYING" "$PREFIX/share/licenses/libusb-COPYING"
cp "$WORK/hidapi/LICENSE-bsd.txt" "$PREFIX/share/licenses/hidapi-LICENSE-bsd.txt"
rm -rf "$PREFIX/share/info" "$PREFIX/share/man" "$PREFIX/share/doc"

case "$TARGET" in
# install names the linker's signature after its temporary copy.
*-apple-darwin) codesign --force --sign - --identifier openocd "$PREFIX/bin/openocd" ;;
esac
pack "$WORK" "$NAME" "$OUT/$NAME.tar.xz"
(cd "$OUT" && { shasum -a 256 "$NAME.tar.xz" 2>/dev/null || sha256sum "$NAME.tar.xz"; } >"$NAME.tar.xz.sha256")
cat "$OUT/$NAME.tar.xz.sha256"
