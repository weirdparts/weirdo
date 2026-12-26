#!/bin/sh
# Run from any directory. Build each chip separately because features unify.
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo fmt --manifest-path examples/embassy-host/Cargo.toml -- --check
cargo fmt --manifest-path examples/graphics-simulator/Cargo.toml -- --check
cargo fmt --manifest-path examples/d121/Cargo.toml -- --check
cargo fmt --manifest-path crates/weirdo/firmware/d121/Cargo.toml -- --check
cargo fmt --manifest-path docs/internal/development/firmware/d121/Cargo.toml -- --check
cargo fmt --manifest-path boards/guition-jc4827q343/Cargo.toml -- --check
cargo fmt --manifest-path docs/internal/development/loader/Cargo.toml -- --check
cargo fmt --manifest-path runtimes/d121/Cargo.toml -- --check
cargo fmt --manifest-path runtimes/ag32/Cargo.toml -- --check
cargo fmt --manifest-path runtimes/ch32/Cargo.toml -- --check
# Aria has a read-only SRAM probe, no persistent runtime or USB upload yet.
(
    cd docs/internal/development/firmware/aria
    rustfmt --check --edition 2024 id.rs
    mkdir -p target
    rustc --edition 2024 --target riscv32imc-unknown-none-elf -C panic=abort \
        -C opt-level=s -C link-arg=-Tsram.x -C strip=symbols id.rs -o target/aria-id.elf
)

cargo test --locked -p weird-vhdl
cargo clippy --locked -p weird-vhdl --all-targets -- -D warnings
cargo test --locked --manifest-path crates/weird-board-config/Cargo.toml --features vhdl
cargo clippy --locked --manifest-path crates/weird-board-config/Cargo.toml -- -D warnings
cargo clippy --locked --manifest-path crates/weird-board-config/Cargo.toml --features vhdl --all-targets -- -D warnings
cargo test --locked -p weirdo-core -p weirdo-debug -p weirdo
cargo clippy --locked -p weirdo-core -p weirdo-debug -p weirdo --all-targets -- -D warnings
cargo clippy --locked --manifest-path boards/guition-jc4827q343/Cargo.toml --target riscv32imac-unknown-none-elf --features embassy-time-driver,embedded-graphics -- -D warnings
sh scripts/check-custom-boards.sh

target=riscv32imac-unknown-none-elf
cargo build --locked -p weird-hal --target "$target" --no-default-features
cargo build --locked -p weird-hal --target "$target" --no-default-features --features async
cargo build --locked -p weird-hal --target "$target" --no-default-features --features embassy
cargo build --locked -p weird-hal --target "$target" --no-default-features --features embedded-graphics
cargo build --locked -p weird-hal --target "$target" --no-default-features --features nor
cargo build --locked -p weird-hal --target "$target" --no-default-features --features ag32vf303kcu6,rt
cargo clippy --locked -p weird-hal --target "$target" --no-default-features --features ag32vf303kcu6,rt -- -D warnings
cargo clippy --locked -p weird-hal-agm --target "$target" --features ag32vf303kcu6,rt -- -D warnings
cargo test --locked -p weird-hal-agm --features ag32vf303kcu6
cargo clippy --locked --manifest-path factory/diretta/Cargo.toml --release --target "$target" -- -D warnings
cargo build --locked -p weird-hal-portable-example --target "$target"
cargo build --locked -p weird-hal-graphics-scene --target "$target"

for chip in d121bav d121bbv; do
    for features in "$chip" "$chip,async" "$chip,embassy" "$chip,rt" "$chip,rt-psram" "$chip,gpio-irq,i2c-probe" "$chip,nor,rt" "$chip,embassy-time-driver" "$chip,embassy-time-driver,embedded-graphics"; do
        cargo build --locked -p weird-hal --target "$target" \
            --no-default-features --features "$features"
        cargo clippy --locked -p weird-hal --target "$target" --features "$features" -- -D warnings
    done
    # AG32 is checked above with its exact part feature. Do not compile its
    # standalone HAL with a D121-only feature set.
    cargo clippy --locked --workspace --exclude weird-hal-agm --all-targets --features "$chip,embassy,embedded-graphics" -- -D warnings
done

sh scripts/check-dependency-boundaries.sh
cargo test --locked -p weird-hal-macros
cargo test --locked -p weird-chip-config
cargo test --locked -p weird-gt911
cargo test --locked -p weird-nor
cargo test --locked -p weird-flash-protocol
cargo test --locked -p weird-app-image
cargo test --locked -p weird-hal-ffi
cargo test --locked -p weird-link
cargo test --locked -p weird-hal --no-default-features
cargo test --locked -p weird-hal --no-default-features --features embedded-graphics
cargo test --locked -p weird-hal-artinchip --features d121bav,embassy-time-driver
cargo build --locked -p weirdo
sh scripts/check-ag32.sh
cli="${CARGO_TARGET_DIR:-$PWD/target}/debug/weirdo"
(
    cd examples/d121
    for example in console interactive; do
        "$cli" build "$example"
    done
    "$cli" --env q343-flash build
)
recovery=$(mktemp -d "${TMPDIR:-/tmp}/weirdo.XXXXXX")
WEIRDO_BIN="$cli" sh docs/internal/development/tools/d121-recovery.sh "$recovery/agent"
WEIRDO_BIN="$cli" sh docs/internal/development/tools/d121-recovery.sh "$recovery/rom" --rom
# Output directories must never be reused, including after partial generation.
cp "$recovery/agent/RECOVER.AIC" "$recovery/original.aic"
if WEIRDO_BIN="$cli" sh docs/internal/development/tools/d121-recovery.sh "$recovery/agent" >"$recovery/refusal.log" 2>&1; then
    echo 'ERROR: recovery tool accepted an existing directory' >&2
    exit 1
fi
grep -q 'already exists' "$recovery/refusal.log"
cmp "$recovery/original.aic" "$recovery/agent/RECOVER.AIC"
for payload in agent rom; do
    test -s "$recovery/$payload/RECOVER.AIC"
    test "$(cat "$recovery/$payload/bootcfg.txt")" = 'boot0=RECOVER.AIC'
done
if "$cli" recovery-files "$recovery/public" >"$recovery/public.log" 2>&1; then
    echo 'ERROR: internal recovery command is exposed by weirdo' >&2
    exit 1
fi
grep -q 'unrecognized subcommand' "$recovery/public.log"
cargo clippy --locked --manifest-path examples/d121/Cargo.toml --target "$target" --release --features console-demo --bin d121bav-bringup -- -D warnings
CARGO_PROFILE_RELEASE_OPT_LEVEL=z cargo clippy --locked --manifest-path examples/d121/Cargo.toml --target "$target" --release --features interactive-demo --bin d121bav-interactive -- -D warnings
for payload in flash-agent rom-recovery; do
    cargo clippy --locked --manifest-path crates/weirdo/firmware/d121/Cargo.toml --target "$target" --release --features "$payload" --bin "d121bav-$payload" -- -D warnings
done
(
    cd docs/internal/development/firmware/d121
    for diagnostic in console psram psram-exec ram-loader scanout panel embassy-panel touch flash-inspect; do
        "$cli" --env "$diagnostic" build
    done
    for pair in console-diagnostic:console-diagnostic psram-diagnostic:psram psram-exec:psram-exec scanout-diagnostic:scanout panel-diagnostic:scanout embassy-panel:embassy-panel touch-diagnostic:touch flash-inspect:flash-inspect; do
        cargo clippy --locked --target "$target" --release --features "${pair%%:*}" --bin "d121bav-${pair#*:}" -- -D warnings
    done
)

failure_log=$(mktemp)
trap 'rm -f "$failure_log"' EXIT HUP INT TERM
for package in weird-hal weird-hal-artinchip; do
    if cargo check --locked -p "$package" --features d121bav,d121bbv >"$failure_log" 2>&1; then
        echo "ERROR: $package accepted two chips" >&2
        exit 1
    fi
    if ! grep -q 'select at most one chip' "$failure_log"; then
        cat "$failure_log" >&2
        echo "ERROR: $package failed for an unexpected reason" >&2
        exit 1
    fi
done
if cargo check --locked -p weird-hal --features ag32vf303kcu6,d121bav >"$failure_log" 2>&1; then
    echo "ERROR: weird-hal accepted AG32 and D121 together" >&2
    exit 1
fi
grep -q 'select exactly one chip family' "$failure_log"
cargo clippy --locked -p weird-hal --features ag32vf303kcu6,embassy-time-driver --target riscv32imc-unknown-none-elf -- -D warnings
cargo clippy --locked -p weird-hal-ffi --features ag32vf303kcu6 --target "$target" -- -D warnings
cargo test --locked -p weird-flash-protocol fabric

RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --exclude weird-hal-agm --no-deps --features d121bav,embassy,embedded-graphics
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p weird-hal-agm --no-deps --features ag32vf303kcu6
cargo clippy --locked --manifest-path examples/embassy-host/Cargo.toml --all-targets -- -D warnings
cargo run --locked --manifest-path examples/embassy-host/Cargo.toml
cargo clippy --locked --manifest-path examples/graphics-simulator/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path examples/graphics-simulator/Cargo.toml
cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml -- --output target/graphics-demo.png
