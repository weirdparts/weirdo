#!/bin/sh
# End-to-end custom project tests; never opens a serial port.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --manifest-path crates/weirdo/Cargo.toml
cli="${CARGO_TARGET_DIR:-$PWD/target}/debug/weirdo"
task_dir=$(mktemp -d "${TMPDIR:-/tmp}/weirdo.XXXXXX")
trap 'rm -rf "$task_dir"' EXIT HUP INT TERM
# Discovery commands work without a selected application or hardware.
"$cli" board list > "$task_dir/boards.txt"
grep -q guition-jc4827q343 "$task_dir/boards.txt"
"$cli" build --list > "$task_dir/examples.txt"
grep -q '^interactive$' "$task_dir/examples.txt"
"$cli" init "$task_dir/initial app" --custom --chip d121bav --runtime embassy
mv "$task_dir/initial app" "$task_dir/custom app"
cd "$task_dir/custom app"
cat >> boards/custom.toml <<'BOARD'

[buses.i2c1]
scl = "PC4"
sda = "PC5"
frequency_hz = 100000

[pins]
status_led = { pin = "PE13", active_high = false }
BOARD
# Configure a heap reserve and larger stack; neither setting expands physical RAM.
sed 's/stack_size = 4096/stack_size = 8192/; s/heap_size = 0/heap_size = 256/' weird.toml > changed.toml
mv changed.toml weird.toml
"$cli" board check boards/custom.toml
"$cli" build
image=target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.aic
test -s "$image"
# A wiring change invalidates an existing image before opening the explicit port.
sed 's/PE13/PE14/' boards/custom.toml > changed.toml
mv changed.toml boards/custom.toml
if "$cli" --port /definitely-not-a-port run "$image" --no-monitor > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: stale board image was accepted' >&2
    exit 1
fi
grep -q 'does not match' "$task_dir/error.log"
"$cli" build
# Invalid shared-pin ownership fails board validation.
sed 's/PE14/PA0/' boards/custom.toml > boards/conflict.toml
if "$cli" board check boards/conflict.toml > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: conflicting pins were accepted' >&2
    exit 1
fi
grep -q 'conflicts' "$task_dir/error.log"
# Same application, a second exact chip, isolated output and memory settings.
sed 's/d121bav/d121bbv/' boards/custom.toml > boards/bbv.toml
cat >> weird.toml <<'ENV'

[env.bbv]
board = "boards/bbv.toml"
manifest_path = "Cargo.toml"
bin = "app"
[env.bbv.memory]
stack_size = 8192
heap_size = 256
ENV
"$cli" build --env bbv
# Both supported input forms reject the wrong chip before any port access.
for wrong_image in target/weirdo/bbv/riscv32imac-unknown-none-elf/release/app target/weirdo/bbv/riscv32imac-unknown-none-elf/release/app.aic; do
    if "$cli" --env prototype --port /definitely-not-a-port run "$wrong_image" --no-monitor > "$task_dir/error.log" 2>&1; then
        echo 'ERROR: wrong-chip image was accepted' >&2
        exit 1
    fi
    grep -q 'does not match' "$task_dir/error.log"
done
echo 'PASS: custom project, pin changes, SRAM allocations, stale-image rejection, and separate BAV/BBV environments'
# Inherited board, per-environment overrides, selected UART, PSRAM map, CPU plan.
cat > boards/revision-c.toml <<'BOARD'
extends = "custom.toml"
id = "revision-c"
[console]
peripheral = "uart2"
tx = "PA4"
rx = "PA5"
[clocks]
cpu_hz = 396000000
[psram]
max_clock_hz = 96000000
[psram.regions.scratch]
offset = 1024
size = 4096
BOARD
cat >> weird.toml <<'ENV'
[env.revision_c]
extends = "prototype"
board = "boards/revision-c.toml"
[env.revision_c.board_overrides.console]
baud = 57600
ENV
"$cli" --env revision_c board config > "$task_dir/resolved.toml"
grep -q 'id = "revision-c"' "$task_dir/resolved.toml"
grep -q 'baud = 57600' "$task_dir/resolved.toml"
"$cli" build --env revision_c
"$cli" --env revision_c board linker custom.x
cat >> weird.toml <<'ENV'
[env.custom_linker]
extends = "revision_c"
linker_script = "custom.x"
ENV
"$cli" build --env custom_linker
# Actual linked-symbol checks apply to a user linker, not only the template.
sed 's/__stack_top - 8192/__stack_top - 4096/' custom.x > wrong.x
cat >> weird.toml <<'ENV'
[env.wrong_linker]
extends = "revision_c"
linker_script = "wrong.x"
ENV
if "$cli" build --env wrong_linker > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: wrong custom linker stack accepted' >&2
    exit 1
fi
grep -q 'Stack differs from board configuration' "$task_dir/error.log"
# Bundled demos build from an external project with alternate geometry and buses.
cat > boards/display.toml <<'BOARD'
extends = "guition-jc4827q343"
remove = ["buses.i2c1"]
id = "alternate-panel"
[console]
peripheral = "uart2"
tx = "PA4"
rx = "PA5"
[buses.i2c0]
scl = "PA8"
sda = "PA9"
frequency_hz = 100000
[touch]
bus = "i2c0"
reset = "PE10"
interrupt = "PE11"
address = 0x14
[display]
route = "rgb888"
width = 320
height = 240
stride_words = 336
[psram.regions.frame_front]
offset = 0
size = 161280
[psram.regions.frame_back]
offset = 161280
size = 161280
BOARD
cat >> weird.toml <<'ENV'
[env.display]
board = "boards/display.toml"
example = "interactive"
[env.display_low]
extends = "display"
example = "interactive"
[env.display_low.board_overrides.display]
route = "rgb565-low"
[env.swapped_touch]
board = "guition-jc4827q343"
example = "interactive"
[env.swapped_touch.board_overrides.touch]
reset = "PD22"
interrupt = "PD23"
ENV
"$cli" build --env display
"$cli" build --env display_low
"$cli" build --env swapped_touch
printf '%s\n' 'PASS: inheritance, overrides, UART2, I2C0, custom linker, PSRAM regions, RGB888/565-low and 320x240 padded framebuffers'
# A valid reservation size still cannot displace the linked application/stack.
sed 's/heap_size = 256/heap_size = 8000/' weird.toml > changed.toml
mv changed.toml weird.toml
if "$cli" build --env prototype > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: linked heap/stack overlap was accepted' >&2
    exit 1
fi
grep -q 'Heap overlaps stack' "$task_dir/error.log"
echo 'PASS: linker rejects actual firmware + heap + stack overflow'

# New named-board scaffolds build after relocation, through both runtime paths.
# Piped stdin must never start a wizard when all required flags are supplied.
for runtime in rust embassy; do
    "$cli" init "$task_dir/q343-$runtime" --board guition-jc4827q343 --runtime "$runtime" </dev/null
    if test "$runtime" = rust; then
        (
            cd "$task_dir/q343-$runtime"
            "$cli" add embedded-graphics@0.8 --no-default-features
            # Compile a type from the added library, without increasing firmware size.
            printf '\nconst _: usize = core::mem::size_of::<embedded_graphics::pixelcolor::Rgb565>();\n' >> src/main.rs
        )
    fi
    mv "$task_dir/q343-$runtime" "$task_dir/moved $runtime"
    (
        cd "$task_dir/moved $runtime"
        "$cli" board check boards/guition-jc4827q343.toml
        "$cli" build
        cargo fmt -- --check
        cargo clippy --locked --target riscv32imac-unknown-none-elf --release -- -D warnings
        cargo tree --locked --edges normal --prefix none > "$task_dir/$runtime-deps.txt"
        if test "$runtime" = rust; then
            cp Cargo.lock "$task_dir/before-sync.lock"
            "$cli" sync --offline
            "$cli" lock --offline
            cmp Cargo.lock "$task_dir/before-sync.lock"
            "$cli" tree --offline --invert embedded-graphics > "$task_dir/library-tree.txt"
            grep -q weird-app "$task_dir/library-tree.txt"
            cargo build --locked --target riscv32imac-unknown-none-elf --release
            sed '/^const _: usize = core::mem::size_of/d' src/main.rs > src/changed.rs
            mv src/changed.rs src/main.rs
            cargo fmt
            "$cli" remove embedded-graphics --offline
            "$cli" sync --offline
            "$cli" build
            if grep -q '^embassy-' "$task_dir/$runtime-deps.txt"; then
                echo 'ERROR: Rust without an executor pulled in Embassy' >&2
                exit 1
            fi
            # Reuse this source with a custom BBV board; no executor or UART0 assumption.
            sed 's/d121bav/d121bbv/; s/uart0/uart2/; s/PA0/PA4/; s/PA1/PA5/' boards/guition-jc4827q343.toml > boards/bbv.toml
            cat >> weird.toml <<'ENV'

[env.bbv]
board = "boards/bbv.toml"
executor = "none"
manifest_path = "Cargo.toml"
bin = "app"
ENV
            "$cli" --env bbv build
            "$cli" --env bbv tree --offline --edges features --invert weird-hal > "$task_dir/bbv-features.txt"
            grep -q 'feature "d121bbv"' "$task_dir/bbv-features.txt"
            if grep -q 'feature "d121bav"' "$task_dir/bbv-features.txt"; then
                echo 'ERROR: tree used the default chip instead of the environment chip' >&2
                exit 1
            fi
        else
            grep -q '^embassy-executor ' "$task_dir/$runtime-deps.txt"
        fi
    )
done
if "$cli" init "$task_dir/missing-selection" </dev/null > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: init accepted an unspecified board without a terminal' >&2
    exit 1
fi
grep -q 'select --board' "$task_dir/error.log"
test ! -e "$task_dir/missing-selection"
for runtime in arduino micropython; do
    "$cli" init "$task_dir/$runtime" --board guition-jc4827q343 --runtime "$runtime" </dev/null
    test -f "$task_dir/$runtime/boards/guition-jc4827q343.toml"
    test ! -e "$task_dir/$runtime/Cargo.toml"
    test ! -e "$task_dir/$runtime/vendor"
    grep -q "framework = \"$runtime\"" "$task_dir/$runtime/weird.toml"
    grep -q 'experimental = true' "$task_dir/$runtime/weird.toml"
    (cd "$task_dir/$runtime" && "$cli" board check boards/guition-jc4827q343.toml)
done
test -f "$task_dir/arduino/src/main.cpp"
test -f "$task_dir/micropython/src/main.py"
if "$cli" init "$task_dir/unknown-runtime" --board guition-jc4827q343 --runtime unknown </dev/null > "$task_dir/error.log" 2>&1; then
    echo 'ERROR: unknown runtime was scaffolded' >&2; exit 1
fi
test ! -e "$task_dir/unknown-runtime"
echo 'PASS: relocated board/runtime scaffolds, BBV without Embassy, and noninteractive init errors'
