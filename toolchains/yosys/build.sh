#!/bin/sh
# Build Yosys as static libraries for linking into ag32-fabric:
#   toolchains/yosys/build.sh <rust host target> <output directory>
# writes <output>/lib (libweird_yosys.a, to link whole, and libyosys-abc.a,
# libfmt.a, libtcl8.6.a, libz.a) and <output>/share/{yosys,tcl8.6}.
# `weird_yosys_main(argc, argv)` is Yosys's command-line entry point.
#
# Needs CMake, Python 3, Bison 3.6+, Flex 2.6+ and GNU m4 on PATH. With
# GLIBC set (e.g. 2.28), a Linux target is compiled by zig against that glibc.
set -eu

TARGET=$1
OUT=$2
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

YOSYS_URL=https://github.com/YosysHQ/yosys/releases/download/v0.71/yosys.tar.gz
YOSYS_SHA256=2ec7c2ee63bb9b4065d6d5fff2786a1455e834f90ede8eb1d47791153ebef2a5
TCL_URL=https://downloads.sourceforge.net/project/tcl/Tcl/8.6.16/tcl8.6.16-src.tar.gz
TCL_SHA256=91cb8fa61771c63c262efb553059b7c7ad6757afa5857af6265e4b0bdc2a14a5
ZLIB_URL=https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz
ZLIB_SHA256=9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23

WORK=$(CDPATH= cd -- "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$WORK"' EXIT
# Reproducible: no build paths or dates in the objects.
export SOURCE_DATE_EPOCH=1796601600 ZERO_AR_DATE=1
MAP="-ffile-prefix-map=$WORK=/build"
mkdir -p "$OUT"
OUT=$(CDPATH= cd -- "$OUT" && pwd)
DEPS="$WORK/deps"
JOBS=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)}

CMAKE_TARGET=
case "$TARGET" in
*-apple-darwin)
    arch=${TARGET%%-*}
    [ "$arch" = aarch64 ] && arch=arm64
    export CC="cc -arch $arch" CXX="c++ -arch $arch" MACOSX_DEPLOYMENT_TARGET=13.0
    export CFLAGS="-O2 $MAP" CXXFLAGS="-O2 $MAP"
    HOST="${TARGET%%-*}-apple-darwin"
    CMAKE_TARGET="-DCMAKE_OSX_ARCHITECTURES=$arch -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 -DYOSYS_ENABLE_HOMEBREW=OFF"
    ;;
*-unknown-linux-gnu)
    HOST="${TARGET%%-*}-linux-gnu"
    if [ -n "${GLIBC:-}" ]; then
        # Configure scripts add their own --target, which zig would misread.
        mkdir -p "$WORK/bin"
        for tool in cc c++; do
            printf '#!/bin/sh\nfor a; do shift; case "$a" in --target=*) ;; *) set -- "$@" "$a" ;; esac; done\nexec zig %s -target %s -fno-sanitize=undefined -g0 "$@" -Wno-error -Wno-error=unused-parameter -Wno-error=unused-variable -Wno-error=unused-function -Wno-date-time\n' \
                "$tool" "$HOST.$GLIBC" >"$WORK/bin/$tool"
            chmod +x "$WORK/bin/$tool"
        done
        printf '#!/bin/sh\nexec zig ar "$@"\n' >"$WORK/bin/ar"
        printf '#!/bin/sh\nexec zig ranlib "$@"\n' >"$WORK/bin/ranlib"
        chmod +x "$WORK/bin/ar" "$WORK/bin/ranlib"
        export CC="$WORK/bin/cc" CXX="$WORK/bin/c++" AR="$WORK/bin/ar" RANLIB="$WORK/bin/ranlib"
        # zig's newer clang turns some of Yosys's warnings into errors (the
        # wrapper's last flags undo that); a cross build finds no headers on its own.
        export CFLAGS="-O2 $MAP -I$DEPS/include" CXXFLAGS="-O2 $MAP -I$DEPS/include"
        CMAKE_TARGET="-DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=${TARGET%%-*} -DCMAKE_AR=$AR -DCMAKE_RANLIB=$RANLIB -DZLIB_ROOT=$DEPS"
    fi
    ;;
*) echo "unsupported target $TARGET" >&2; exit 1 ;;
esac

fetch() {
    curl -fsSL --retry 3 -o "$WORK/$2" "$1"
    echo "$3  $WORK/$2" | { shasum -a 256 -c - 2>/dev/null || sha256sum -c -; } >/dev/null
    mkdir "$WORK/${2%%.*}"
    tar -xzf "$WORK/$2" -C "$WORK/${2%%.*}" --strip-components "$4"
}

fetch "$ZLIB_URL" zlib.tar.gz "$ZLIB_SHA256" 1
(cd "$WORK/zlib" && CHOST=$HOST ./configure --static --prefix="$DEPS" >/dev/null &&
    make -j"$JOBS" >/dev/null && make install >/dev/null)

fetch "$TCL_URL" tcl.tar.gz "$TCL_SHA256" 1
# Tcl's configure asks uname for the system, not --host.
TCL_PATH=$PATH
case "$TARGET" in
*-linux-gnu)
    mkdir -p "$WORK/uname"
    printf '#!/bin/sh\ncase "$1" in -s) echo Linux ;; -r) echo 4.0 ;; *) exec /usr/bin/uname "$@" ;; esac\n' >"$WORK/uname/uname"
    chmod +x "$WORK/uname/uname"
    TCL_PATH="$WORK/uname:$PATH"
    ;;
esac
# Tcl compiles its prefix in; a fixed one keeps the build path out (the
# script library is found through TCL_LIBRARY at run time).
(cd "$WORK/tcl/unix" &&
    PATH=$TCL_PATH ./configure -q --host="$HOST" --prefix=/opt/tcl --disable-shared --enable-static \
        --disable-corefoundation --disable-zipfs \
        CPPFLAGS="-I$DEPS/include" LDFLAGS="-L$DEPS/lib" &&
    make -j"$JOBS" >/dev/null &&
    make install-binaries install-headers install-libraries INSTALL_ROOT="$WORK/tcl-root" >/dev/null)
cp -R "$WORK/tcl-root/opt/tcl/." "$DEPS/"
sed -i.orig "s|/opt/tcl|$DEPS|g" "$DEPS/lib/pkgconfig/tcl.pc" "$DEPS/lib/tclConfig.sh"

# Tcl on macOS adds a host /usr/local/include search path, which may
# not exist on Apple silicon. Use only the staged Tcl headers for Yosys.
sed -i.bak 's|^[Cc][Ff]lags:.*|Cflags: -I${includedir}|' "$DEPS/lib/pkgconfig/tcl.pc"

fetch "$YOSYS_URL" yosys.tar.gz "$YOSYS_SHA256" 0
if [ -n "${GLIBC:-}" ]; then
    # CMake would add the directory of flex's FlexLexer.h, on Linux the
    # host's /usr/include, ahead of the target's C library headers.
    cp "$(dirname "$(command -v flex)")/../include/FlexLexer.h" "$DEPS/include/"
    CMAKE_TARGET="$CMAKE_TARGET -DFLEX_INCLUDE_DIR=$DEPS/include"
fi
export PKG_CONFIG_PATH="$DEPS/lib/pkgconfig" PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig"
pkg-config --cflags --libs tcl
cmake -S "$WORK/yosys" -B "$WORK/build" -G "Unix Makefiles" \
    -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DYOSYS_USE_BUNDLED_LIBS=ON \
    -DYOSYS_ENABLE_UNIT_TESTS=OFF -DYOSYS_WITHOUT_LIBFFI=ON -DYOSYS_WITHOUT_READLINE=ON \
    -DYOSYS_WITHOUT_EDITLINE=ON -DYOSYS_WITHOUT_SLANG=ON \
    -DYOSYS_ABC_EXECUTABLE=INTEGRATED-NOTFOUND -DCMAKE_PREFIX_PATH="$DEPS" \
    $CMAKE_TARGET >/dev/null
# The version string names the compiler by path, here a temporary wrapper.
sed -i.orig "s|$WORK/bin/||" "$WORK/build/kernel/version.cc"
cmake --build "$WORK/build" -j"$JOBS" >/dev/null

# Every object the yosys executable links, as one archive, with main renamed.
mkdir -p "$OUT/lib" "$OUT/share"
build="$WORK/build"
objects=$(tr ' ' '\n' <"$build/CMakeFiles/yosys.dir/link.txt" | grep '\.o$' | grep -v 'yosys_driver.dir/driver.cc.o')
driver_command=$(python3 -c "
import json, sys
for e in json.load(open('$build/compile_commands.json')):
    if e['file'].endswith('kernel/driver.cc'):
        print(e['command']); break")
(cd "$build/kernel" && eval "$(echo "$driver_command" | sed 's/ -o [^ ]*/ -Dmain=weird_yosys_cxx_main -o driver_lib.o/')")
printf 'int weird_yosys_cxx_main(int, char **);\nextern "C" int weird_yosys_main(int argc, char **argv) { return weird_yosys_cxx_main(argc, argv); }\n' >"$WORK/shim.cc"
$CXX -O2 -c "$WORK/shim.cc" -o "$build/kernel/shim.o"
rm -f "$OUT/lib/libweird_yosys.a"
(cd "$build" && ${AR:-ar} rcs "$OUT/lib/libweird_yosys.a" $objects kernel/driver_lib.o kernel/shim.o)
${RANLIB:-ranlib} "$OUT/lib/libweird_yosys.a"
cp "$build/libyosys-abc.a" "$build/_deps/fmt-build/libfmt.a" "$DEPS/lib/libtcl8.6.a" "$DEPS/lib/libz.a" "$OUT/lib/"
rm -rf "$OUT/share/yosys" "$OUT/share/tcl8.6"
cp -R "$build/share" "$OUT/share/yosys"
cp -R "$DEPS/lib/tcl8.6" "$OUT/share/tcl8.6"
mkdir -p "$OUT/share/licenses"
cp "$WORK/yosys/COPYING" "$OUT/share/licenses/yosys-COPYING"
cp "$WORK/tcl/license.terms" "$OUT/share/licenses/tcl-license.terms"
cp "$WORK/zlib/LICENSE" "$OUT/share/licenses/zlib-LICENSE"
cp "$WORK/yosys/abc/copyright.txt" "$OUT/share/licenses/abc-copyright.txt"
echo "yosys 0.71 for $TARGET in $OUT"
