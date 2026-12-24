#!/bin/sh
# Build Icarus Verilog for WebAssembly, as the browser and desktop IDE run it:
#   toolchains/icarus/build.sh
# writes icarus.pack beside this script, a gzip of "path size" lines, a blank
# line and the files: ivlpp.wasm (preprocessor), ivl.wasm (compiler, with its
# vvp code generator) and vvp.wasm (simulator, with the standard system
# tasks). They are WASI commands. Commit the pack with changes made here.
#
# Needs zig 0.17, a C compiler, Bison 3+, Flex 2.5+, gperf and make on PATH.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
URL=https://codeload.github.com/steveicarus/iverilog/tar.gz/refs/tags/v13_0
SHA256=c897bbfa9848688982c6d5c30529fc29d68df0b9ff22ffa73bad89db73a7ce49

WORK=$(CDPATH= cd -- "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$WORK"' EXIT
export ZIG_LOCAL_CACHE_DIR="$WORK/zig" SOURCE_DATE_EPOCH=1796601600
JOBS=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)}
mkdir -p "$WORK/bin" "$WORK/out"

for tool in cc c++; do
    [ "$tool" = cc ] && flags= || flags=-fno-exceptions
    printf '#!/bin/sh\nexec zig %s -target wasm32-wasi -fno-sanitize=undefined -g0 -ffile-prefix-map="%s"=. -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_PROCESS_CLOCKS -include "%s/wasi.h" %s "$@"\n' \
        "$tool" "$WORK" "$HERE" "$flags" >"$WORK/bin/$tool"
    chmod +x "$WORK/bin/$tool"
done
printf '#!/bin/sh\nexec zig ar "$@"\n' >"$WORK/bin/ar"
chmod +x "$WORK/bin/ar"

curl -fsSL "$URL" -o "$WORK/source.tar.gz"
echo "$SHA256  $WORK/source.tar.gz" | shasum -a 256 -c - >/dev/null
mkdir "$WORK/icarus"
tar xzf "$WORK/source.tar.gz" -C "$WORK/icarus" --strip-components 1 --exclude '*/ivtest'
cd "$WORK/icarus"
# From here on the file is a writer thread for LXT2 waves, which need zlib.
sed -i.orig -e '/^static std::thread/,$d' -E -e '/<(thread|mutex|condition_variable)>/d' vpi/vcd_priv2.cc
CC="$WORK/bin/cc" CXX="$WORK/bin/c++" AR="$WORK/bin/ar" RANLIB=true CC_FOR_BUILD=cc \
    CFLAGS=-O2 CXXFLAGS=-O2 ac_cv_lib_z_gzwrite=no ac_cv_header_sys_resource_h=no \
    ./configure --host=wasm32-unknown-wasi --prefix=/icarus >/dev/null

# The makefiles' own object lists, without the shared libraries they link.
objects() {
    printf 'include Makefile\nlist:\n\t@echo $(%s)\n' "$2" | make -s -C "$1" -f - list
}
build() {
    dir=$1
    shift
    make -s -C "$dir" dep 2>/dev/null || true
    make -s -C "$dir" -j "$JOBS" "$@"
}
in_dir() {
    dir=$1
    shift
    for object; do printf '%s/%s ' "$dir" "$object"; done
}
link() {
    out=$1
    shift
    "$WORK/bin/c++" -O2 -s -Wl,-z,stack-size=8388608 -o "$WORK/out/$out" "$@" \
        -lwasi-emulated-signal -lwasi-emulated-process-clocks
}

make -s config.h _pli_types.h version_tag.h
IVL=$(objects . O)
VVP="main.o $(objects vvp O)"
TARGET=$(objects tgt-vvp O)
SYSTEM="$(objects vpi O) $(objects vpi OPP)"
build . $IVL
build ivlpp main.o lexor.o
build tgt-vvp $TARGET
build vvp $VVP
build vpi $SYSTEM
# Each module of system tasks names its table the same.
startup() {
    "$WORK/bin/cc" -O2 -std=gnu11 -I. -Ivpi -Dvlog_startup_routines="$2_startup" \
        -c "vpi/$1.c" -o "vpi/$1.o"
}
startup sys_table system
startup v2005_math v2005_math
startup v2009_table v2009
startup va_math va_math
build vpi sys_clog2.o v2009_array.o v2009_bitvec.o v2009_enum.o v2009_string.o
VPI=$(in_dir vpi $SYSTEM sys_clog2.o v2005_math.o va_math.o \
    v2009_table.o v2009_array.o v2009_bitvec.o v2009_enum.o v2009_string.o)
"$WORK/bin/cc" -O2 -DIVL -c "$HERE/modules.c" -o ivl-modules.o
"$WORK/bin/cc" -O2 -c "$HERE/modules.c" -o vvp-modules.o

link ivlpp.wasm ivlpp/main.o ivlpp/lexor.o
link ivl.wasm $IVL $(in_dir tgt-vvp $TARGET) $VPI ivl-modules.o
link vvp.wasm $(in_dir vvp $VVP) $VPI vvp-modules.o

cd "$WORK/out"
{
    for tool in ivlpp ivl vvp; do echo "$tool.wasm $(($(wc -c <$tool.wasm)))"; done
    echo
    cat ivlpp.wasm ivl.wasm vvp.wasm
} | gzip -9n >"$HERE/icarus.pack"
