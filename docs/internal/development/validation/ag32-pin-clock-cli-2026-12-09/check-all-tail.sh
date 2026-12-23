set -eu
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --exclude weird-hal-agm --no-deps --features d121bav,embassy,embedded-graphics
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p weird-hal-agm --no-deps --features ag32vf303kcu6
cargo clippy --locked --manifest-path examples/embassy-host/Cargo.toml --all-targets -- -D warnings
cargo run --locked --manifest-path examples/embassy-host/Cargo.toml
cargo clippy --locked --manifest-path examples/graphics-simulator/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path examples/graphics-simulator/Cargo.toml
cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml -- --output target/graphics-demo.png
