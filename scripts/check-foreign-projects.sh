#!/bin/sh
# Verify copied projects with the bundled SDK, without opening real hardware.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
cargo build --release --locked -p weirdo
cli="${CARGO_TARGET_DIR:-$root/target}/release/weirdo"
test_root=$(mktemp -d "${TMPDIR:-/tmp}/weirdo.XXXXXX")
trap 'rm -rf "$test_root"' EXIT HUP INT TERM
unset WEIRDO_SDK WEIRDO_ENV WEIRDO_CONFIG NEWLIB_INCLUDE FFI_LLVM_BIN WEIRD_RUNTIME_SOURCES
# A fresh shared tool store, in a path containing spaces, used by every project.
export WEIRDO_HOME="$test_root/weirdo home"
for framework in arduino micropython; do
    project="$test_root/copied $framework"
    mkdir -p "$project"
    cp "examples/$framework/multitouch/weird.toml" "$project/"
    cp -R "examples/$framework/multitouch/src" "$project/"
    (cd "$project" && "$cli" sync --locked && "$cli" sync --locked --offline && "$cli" build)
    image="$project/target/weirdo/q343/application.wapp"
    test -s "$image"
    if (cd "$project" && "$cli" --port "$test_root" run "$image" --no-monitor) > "$test_root/$framework-run.log" 2>&1; then
        echo 'ERROR: accepted a directory as a serial port' >&2; exit 1
    fi
    grep -F "guition-jc4827q343 on $test_root." "$test_root/$framework-run.log"
    # A RAM environment must refuse persistent programming before port access.
    if (cd "$project" && "$cli" --port "$test_root" flash "$image") > "$test_root/$framework-flash.log" 2>&1; then
        echo 'ERROR: foreign project allowed persistent flashing' >&2; exit 1
    fi
    grep -q "flash requires boot='d121-spi-nor'" "$test_root/$framework-flash.log"
    (cd "$project" && "$cli" --env q343-flash build)
    persistent="$project/target/weirdo/q343-flash/application.wapp"
    test -s "$persistent"
    if (cd "$project" && "$cli" --env q343-flash --port "$test_root" flash "$persistent") > "$test_root/$framework-persistent.log" 2>&1; then
        echo 'ERROR: accepted a directory as a flash port' >&2; exit 1
    fi
    grep -q 'Error: opening' "$test_root/$framework-persistent.log"
    if (cd "$project" && "$cli" --env q343-flash --port "$test_root" flash "$image") > "$test_root/$framework-identity.log" 2>&1; then
        echo 'ERROR: accepted an image with a different partition identity' >&2; exit 1
    fi
    grep -q 'application header: Identity' "$test_root/$framework-identity.log"
    (cd "$project" && "$cli" tree --offline) > "$test_root/$framework-libraries.log" 2>&1
    test ! -s "$test_root/$framework-libraries.log"
    sh scripts/check-foreign-libraries.sh "$cli" "$project" "$framework"
    sh scripts/check-upstream-libraries.sh "$cli" "$project" "$framework"

    if test "$framework" = arduino; then
        # Force numeric String, allocation and all compatibility adapters into
        # a real target image. The multitouch sketch alone does not link them.
        compatibility="$test_root/arduino compatibility"
        mkdir -p "$compatibility"
        cp docs/internal/development/runtime-probes/arduino-compatibility/weird.toml "$compatibility/"
        cp -R docs/internal/development/runtime-probes/arduino-compatibility/src "$compatibility/"
        (cd "$compatibility" && "$cli" build)
        test -s "$compatibility/target/weirdo/q343/application.wapp"

        # Link LittleFS and File/Stream operations through a relocated project.
        filesystem="$test_root/arduino filesystem"
        mkdir -p "$filesystem"
        cp examples/arduino/filesystem/weird.toml "$filesystem/"
        cp -R examples/arduino/filesystem/src "$filesystem/"
        (cd "$filesystem" && "$cli" build && "$cli" --env q343-flash build)
        test -s "$filesystem/target/weirdo/q343/application.wapp"
        test -s "$filesystem/target/weirdo/q343-flash/application.wapp"
    fi

    # Build the actual init template after relocation, with no repository paths.
    generated="$test_root/generated $framework"
    "$cli" init "$generated" --board guition-jc4827q343 --runtime "$framework"
    mv "$generated" "$test_root/relocated $framework"
    generated="$test_root/relocated $framework"
    (cd "$generated" && "$cli" sync --locked --offline && "$cli" build)
    test -s "$generated/target/weirdo/prototype/application.wapp"

    # Reuse the shared tools while changing actual board capabilities and part.
    # This is a synthetic fixture, never a catalog or hardware support claim.
    mkdir -p "$project/boards"
    cp docs/internal/development/runtime-probes/boards/d121bbv-uart2.toml "$project/boards/fixture.toml"
    cat > "$project/weird.toml" <<EOF
schema = 1
default_env = "fixture"
[toolchain]
version = "2026.10.31"
[env.fixture]
board = "boards/fixture.toml"
framework = "$framework"
experimental = true
executor = "none"
features = []
[env.fixture-flash]
extends = "fixture"
boot = "d121-spi-nor"
[env.fixture-flash.flash.application]
offset = 0x40000
size = 0x200000
EOF
    if test "$framework" = arduino; then
        cat > "$project/src/main.cpp" <<'SOURCE'
#include <weird/Time.h>
void setup() {}
void loop() { weird::time::sleepMs(10); }
SOURCE
    else
        cat > "$project/src/main.py" <<'SOURCE'
from weird import board
assert board.displays() == ()
assert board.touches() == ()
print("Development portability fixture; no physical board qualified")
SOURCE
    fi
    (cd "$project" && "$cli" board check boards/fixture.toml && "$cli" build)
    fixture_image="$project/target/weirdo/fixture/application.wapp"
    grep -q 'MICROPY_HW_BOARD_NAME "development-d121bbv-uart2"' "$project/target/weirdo/fixture/weird_board.h"
    grep -q 'MICROPY_HW_MCU_NAME "D121BBV"' "$project/target/weirdo/fixture/weird_board.h"
    grep -q 'LENGTH = 8388608 - 64K' "$project/target/weirdo/fixture/application.x"
    # Different console routing must still build the ROM-UART first stage.
    if (cd "$project" && "$cli" --port "$test_root" run "$fixture_image" --no-monitor) > "$test_root/$framework-fixture-run.log" 2>&1; then
        echo 'ERROR: fixture accepted a directory as a serial port' >&2; exit 1
    fi
    grep -q 'development-d121bbv-uart2 on' "$test_root/$framework-fixture-run.log"
    if (cd "$project" && "$cli" --port "$test_root" run "$image" --no-monitor) > "$test_root/$framework-wrong-board.log" 2>&1; then
        echo 'ERROR: fixture accepted the Q343 image' >&2; exit 1
    fi
    grep -q 'application header: Identity' "$test_root/$framework-wrong-board.log"
    (cd "$project" && "$cli" --env fixture-flash build)
    if (cd "$project" && "$cli" --env fixture-flash --port "$test_root" flash target/weirdo/fixture-flash/application.wapp) > "$test_root/$framework-fixture-flash.log" 2>&1; then
        echo 'ERROR: fixture accepted a directory as a flash port' >&2; exit 1
    fi
    grep -q 'Error: opening' "$test_root/$framework-fixture-flash.log"
done
for runtime in rust embassy; do
    project="$test_root/fixture $runtime"
    "$cli" init "$project" --custom --from "$root/docs/internal/development/runtime-probes/boards/d121bbv-uart2.toml" --runtime "$runtime"
    (cd "$project" && "$cli" build)
done
echo 'PASS: Q343 and custom D121BBV projects, all four runtimes, RAM/NOR stages and identity refusals'

# Exercise both adapters and the packaged SDK without a probe or a new route.
# The reviewed switch lesson uses the starters' USB and IO18 GPIO circuit.
(
    export WEIRDO_AG32_FABRIC="$test_root/diretta-fabric"
    export TEST_FABRIC="$root/docs/src/lessons/switch-lights.bin"
    mkdir -p "$WEIRDO_AG32_FABRIC/bin" "$WEIRDO_AG32_FABRIC/data/chipdb"
    cat > "$WEIRDO_AG32_FABRIC/bin/ag32-fabric" <<'END'
#!/bin/sh
set -eu
test "$1" = build
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
grep -q 'weird_usb0 core_usb' "$dir/top.v"
grep -q 'weird_gpio core_lights' "$dir/top.v"
cp "$TEST_FABRIC" "$dir/fabric.bin"
END
    chmod +x "$WEIRDO_AG32_FABRIC/bin/ag32-fabric"
    for runtime in arduino micropython; do
        "$cli" init "$test_root/starter" --board diretta --runtime "$runtime"
        project="$test_root/diretta $runtime"
        mv "$test_root/starter" "$project"
        (cd "$project" && "$cli" sync --locked && "$cli" sync --locked --offline && "$cli" build)
        output="$project/target/weirdo/prototype/riscv32imac-unknown-none-elf/release"
        test -s "$output/$runtime.bin"
        if test "$runtime" = micropython; then
            test "$(wc -c < "$output/micropython.bin")" -eq 36864
            test "$(wc -c < "$output/micropython-vm.bin")" -eq 99944
            LC_ALL=C grep -aq 'MicroPython v1.29.0' "$output/micropython.bin"
        fi
    done
)
echo 'PASS: relocated Diretta Arduino and MicroPython USB flash projects'
