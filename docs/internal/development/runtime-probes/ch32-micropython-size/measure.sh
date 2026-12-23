#!/bin/sh
# Size-only MicroPython builds for CH32X035 (RV32IMC). Nothing here runs on hardware.
#   sh measure.sh TOOLCHAIN_ROOT OUT_DIR [SAVE_RESTORE_OBJ]
# Set ROWS="name ..." to build only those rows.
# TOOLCHAIN_ROOT is a project's .weirdo/toolchains/2026.10.31/<host> (zig clang,
# rust-lld, python, newlib headers and the pinned upstream MicroPython source).
# SAVE_RESTORE_OBJ supplies __riscv_save_N/__riscv_restore_N for -msave-restore
# variants; by default the bundled save-restore.S is assembled.
set -eu
tc=$(cd "$1" && pwd); mkdir -p "$2"; out=$(cd "$2" && pwd); sr=${3:-}
port=$(cd "$(dirname "$0")" && pwd)
host=$(ls "$tc/rust/lib/rustlib" | grep -v '^riscv\|^components\|^etc\|^install\|^manifest' | head -n 1)
llvm="$tc/rust/lib/rustlib/$host/bin"
mkdir -p "$out"
# Build-local copy of upstream with Weirdo's two zig preprocessor patches.
if test ! -d "$out/micropython"; then
    mkdir -p "$out/micropython" && cp -R "$tc/micropython/." "$out/micropython/" && chmod -R u+w "$out/micropython"
    "$tc/python/bin/python3" - "$out/micropython" <<'PY'
import sys, os
root = sys.argv[1]
p = os.path.join(root, "py/makeqstrdefs.py"); s = open(p).read()
b = "batch_size = (len(sources) + cpus - 1) // cpus"; assert s.count(b) == 1
open(p, "w").write(s.replace(b, "batch_size = 1"))
p = os.path.join(root, "py/py.mk"); s = open(p).read()
old = "\t$(Q)$(CAT) $(PY_QSTR_DEFS) $(QSTR_DEFS) $(QSTR_DEFS_COLLECTED) | $(SED) 's/^Q(.*)/\"&\"/' | $(CPP) $(CFLAGS) - | $(SED) 's/^\\\"\\(Q(.*)\\)\\\"/\\1/' > $(HEADER_BUILD)/qstrdefs.preprocessed.h"
assert s.count(old) == 1
new = ("\t$(Q)$(CAT) $(PY_QSTR_DEFS) $(QSTR_DEFS) $(QSTR_DEFS_COLLECTED) > $(HEADER_BUILD)/qstrdefs.input.h\n"
       "\t$(Q)$(SED) 's/^Q(.*)/\"&\"/' $(HEADER_BUILD)/qstrdefs.input.h > $(HEADER_BUILD)/qstrdefs.quoted.h\n"
       "\t$(Q)$(CPP) $(CFLAGS) -x c $(HEADER_BUILD)/qstrdefs.quoted.h > $(HEADER_BUILD)/qstrdefs.output.h\n"
       "\t$(Q)$(SED) 's/^\\\"\\(Q(.*)\\)\\\"/\\1/' $(HEADER_BUILD)/qstrdefs.output.h > $(HEADER_BUILD)/qstrdefs.preprocessed.h")
open(p, "w").write(s.replace(old, new))
PY
fi
cat > "$out/target-cc" <<CC
#!/bin/sh
exec '$tc/zig/zig' clang --target=riscv32-unknown-none-elf -march=rv32imc -mabi=ilp32 -resource-dir '$tc/zig/lib' "\$@"
CC
chmod +x "$out/target-cc"
if test -z "$sr"; then
    sr="$out/save-restore.o"
    "$out/target-cc" -c "$port/save-restore.S" -o "$sr"
fi
build() {
    name=$1; shift
    case " ${ROWS:-$name} " in *" $name "*) ;; *) return 0 ;; esac
    rm -rf "$out/$name"
    if "$tc/bin/make" -C "$port" -j8 MICROPY_DIR="$out/micropython" PORT_DIR="$port" BUILD="$out/$name" \
        TARGET_CC="$out/target-cc" PYTHON="$tc/python/bin/python3" LLVM_BIN="$llvm" RUST_LLD="$llvm/rust-lld" \
        NEWLIB_INCLUDE="$tc/newlib/newlib/libc/include" "$@" > "$out/$name.log" 2>&1; then
        "$llvm/llvm-size" -A "$out/$name/firmware.elf" | awk -v n="$name" '
            $1 == ".text" {t = $2} $1 == ".rodata" {r = $2} $1 == ".data" {d = $2} $1 == ".bss" {b = $2}
            END {printf "%-28s flash %6d (text %6d rodata %6d data %4d) bss %5d\n", n, t + r + d, t, r, d, b}'
    else
        printf '%-28s FAILED, see %s\n' "$name" "$out/$name.log"
    fi
}
NONE=-DMICROPY_ERROR_REPORTING=MICROPY_ERROR_REPORTING_NONE
TRIM="-DMICROPY_ENABLE_EXTERNAL_IMPORT=0 -DMICROPY_PY_SYS=0 -DMICROPY_PY_BUILTINS_EVAL_EXEC=0"
build baseline-os
build compress COMPRESS=1
build compress-no-builtin COMPRESS=1 EXTRA_CFLAGS=-fno-builtin
build oz OPT=-Oz
build oz-lto OPT=-Oz EXTRA_CFLAGS=-flto
build os-error-none EXTRA_CFLAGS="$NONE"
build os-no-frozen FROZEN=0
build os-no-import EXTRA_CFLAGS=-DMICROPY_ENABLE_EXTERNAL_IMPORT=0
build os-no-sys EXTRA_CFLAGS=-DMICROPY_PY_SYS=0
build os-no-eval-exec EXTRA_CFLAGS=-DMICROPY_PY_BUILTINS_EVAL_EXEC=0
build os-save-restore EXTRA_CFLAGS=-msave-restore EXTRA_OBJ="$sr"
build repl-smallest OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="-msave-restore -flto -fno-jump-tables $NONE $TRIM"
build frozen-only-smallest OPT=-Oz FROZEN=1 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="-msave-restore -flto -fno-jump-tables $NONE -DMICROPY_PY_SYS=0 -DMICROPY_ENABLE_COMPILER=0"
# 2026-11-11 levers on top of repl-smallest (one at a time, then combined).
SMALL="-msave-restore -flto -fno-jump-tables $NONE $TRIM"
build repl-no-outliner OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL" \
    EXTRA_LDFLAGS="-O2 --icf=all -mllvm -enable-machine-outliner=never"
build repl-lto-o1 OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL" EXTRA_LDFLAGS="-O2 --icf=all --lto-O1"
build repl-short-enums OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL -fshort-enums" EXTRA_LDFLAGS="-O2 --icf=all"
build repl-no-gc-clear OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL -DMICROPY_GC_CONSERVATIVE_CLEAR=0" \
    EXTRA_LDFLAGS="-O2 --icf=all"
build repl-history-1 OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL -DMICROPY_READLINE_HISTORY_SIZE=1" \
    EXTRA_LDFLAGS="-O2 --icf=all"
# What a port must add back: Ctrl-C (KeyboardInterrupt) for the REPL.
build repl-kbd OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$SMALL -DMICROPY_KBD_EXCEPTION=1" \
    EXTRA_LDFLAGS="-O2 --icf=all"
# Smallest REPL a port could ship: the winners above plus Ctrl-C. Same without LTO for per-object sizes.
FLOOR="$SMALL -DMICROPY_KBD_EXCEPTION=1 -DMICROPY_READLINE_HISTORY_SIZE=1"
build repl-port-floor OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$FLOOR" EXTRA_LDFLAGS="-O2 --icf=all"
build repl-port-floor-no-lto OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_CFLAGS="$(echo "$FLOOR" | sed 's/-flto //')" \
    EXTRA_LDFLAGS="-O2 --icf=all"
# No on-device compiler: frozen bytecode only, or .mpy input compiled on the host.
build host-compiled-repl OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="-msave-restore -flto -fno-jump-tables $NONE $TRIM -DMICROPY_ENABLE_COMPILER=0 -DMICROPY_PERSISTENT_CODE_LOAD=1 -DMICROPY_KBD_EXCEPTION=1"
build host-compiled-core OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="-msave-restore -flto -fno-jump-tables $NONE $TRIM -DMICROPY_ENABLE_COMPILER=0 -DMICROPY_PERSISTENT_CODE_LOAD=1 -DMICROPY_KBD_EXCEPTION=1 -DMICROPY_PY_TIME=0 -DMICROPY_PY_IO=0 -DMICROPY_CONFIG_ROM_LEVEL=MICROPY_CONFIG_ROM_LEVEL_CORE_FEATURES"
# Upstream feature levels (MINIMUM < CORE < BASIC) with the same trims.
LVL="-msave-restore -flto -fno-jump-tables $NONE $TRIM -DMICROPY_PY_TIME=0 -DMICROPY_PY_IO=0"
build level-core OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="$LVL -DMICROPY_CONFIG_ROM_LEVEL=MICROPY_CONFIG_ROM_LEVEL_CORE_FEATURES"
build level-basic OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="$LVL -DMICROPY_CONFIG_ROM_LEVEL=MICROPY_CONFIG_ROM_LEVEL_BASIC_FEATURES"
build level-core-terse OPT=-Oz FROZEN=0 EXTRA_OBJ="$sr" EXTRA_LDFLAGS="-O2 --icf=all" \
    EXTRA_CFLAGS="-msave-restore -flto -fno-jump-tables $TRIM -DMICROPY_PY_TIME=0 -DMICROPY_PY_IO=0 -DMICROPY_ERROR_REPORTING=MICROPY_ERROR_REPORTING_TERSE -DMICROPY_CONFIG_ROM_LEVEL=MICROPY_CONFIG_ROM_LEVEL_CORE_FEATURES"
