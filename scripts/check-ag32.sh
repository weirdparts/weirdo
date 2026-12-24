#!/bin/sh
# Host-only AG32/Diretta checks. No debug probe or target access.
set -eu
cd "$(dirname "$0")/.."

cargo test --locked -p weird-board-config ag32
cargo test --locked -p weirdo init::tests
cargo test --locked -p weirdo ag32_usb
cargo fmt --manifest-path factory/diretta/Cargo.toml -- --check
cargo build --locked -p weirdo
cli="${CARGO_TARGET_DIR:-$PWD/target}/debug/weirdo"
sh scripts/sdk-lock.sh --check

"$cli" board check board-definitions/diretta.toml

# Research tools read the checkout without a project, probe or managed compiler.
python3 scripts/test-chipdb.py
"$cli" chipdb validate
"$cli" chipdb inspect X13Y4 | grep -q BramTILE
"$cli" chipdb explain X10Y1_OMUX00.X11Y1_RMUX18 | grep 'CFG_RMUX3\[7\] byte 91174 mask 32'
"$cli" chipdb coverage --package q32 | grep 'Q32_PIN21_BUF0_V1'
"$cli" chipdb conflicts --limit 1
"$cli" chipdb unverified --limit 1
"$cli" chipdb uncorroborated --limit 1

tmp=$(mktemp -d "${TMPDIR:-/tmp}/weirdo.XXXXXX")
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
# A board-only command must also preserve the loader outside a project.
(cd "$tmp" && "$cli" --board diretta erase) >"$tmp/no-project.log" 2>&1 && exit 1 || true
grep -q 'USB loader stays installed' "$tmp/no-project.log"
project="$tmp/project"
"$cli" init "$project" --board diretta
(
    cd "$project"
    test ! -e vendor/weird-hal/crates/weird-agrv2k
    (cd vendor/weird-hal && cargo metadata --locked --format-version 1 >/dev/null)
    # Q32 header, empty test payload and the independently computed CRC-32/BZIP2.
    export TEST_FABRIC="$tmp/empty-fabric.bin"
    python3 -c 'import sys; sys.stdout.buffer.write(bytes.fromhex("402000010000ffff") + bytes(99932) + bytes.fromhex("25ea423b"))' >"$TEST_FABRIC"
    # The fabric toolchain and OpenOCD are stand-ins: a fake ag32-fabric
    # release that checks the design it is handed, and a fake OpenOCD that
    # answers like an AG32.
    export WEIRDO_AG32_FABRIC="$tmp/ag32-fabric" WEIRDO_AG32_OPENOCD="$tmp/openocd"
    mkdir -p "$WEIRDO_AG32_FABRIC/bin" "$WEIRDO_AG32_FABRIC/data/chipdb"
    cat >"$WEIRDO_AG32_FABRIC/bin/ag32-fabric" <<'END'
#!/bin/sh
[ "$1" = build ] || exit 2
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
if grep -q 'weird_usb0 core_usb' "$dir/top.v"; then
    grep -q '"sysclk_mhz": 20' "$2" || exit 1
    grep -q '"usb_divider": 5' "$2" || exit 1
else
    grep -q 'weird_pwm core_dim(.clk(clk), .bus_we(bus_write & (bus_core == 3.d0))' "$dir/top.v" || exit 1
    grep -q '^set_io led_out PIN_18$' "$dir/board.pcf" || exit 1
fi
cp "$TEST_FABRIC" "$dir/fabric.bin"
END
    cat >"$WEIRDO_AG32_OPENOCD" <<'END'
#!/bin/sh
for arg; do
    case "$arg" in
    "mdw 0x3000100") echo "0x03000100: ${DEVICE:-40200001}" >&2 ;;
    "mdw 0x20001000 4") echo "0x20001000: 41473332 ${DEVICE:-40200001} 40801125 200000e8" >&2 ;;
    "mdw 0x20001000 6") echo "0x20001000: 41473332 ${DEVICE:-40200001} 40801125 200000e8 ${FABRIC_STATUS:-000f0002} 00000076" >&2 ;;
    esac
done
END
    chmod +x "$WEIRDO_AG32_FABRIC/bin/ag32-fabric" "$WEIRDO_AG32_OPENOCD"

    # Link the automatic reset hook even though the starter main only spins.
    "$cli" build
    elf="target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app"
    test -s "$elf"
    test -s "$elf.bin"
    LC_ALL=C grep -aq 'Diretta' "$elf.bin"
    "$cli" init "$tmp/cooperative" --board diretta --runtime embassy
    (cd "$tmp/cooperative" && "$cli" sync && "$cli" build)
    test -s "$tmp/cooperative/target/weirdo/prototype/riscv32imc-unknown-none-elf/release/app.bin"
    # Removing the USB section leaves a valid, smaller USB-loaded program.
    sed -i.bak '/^\[env.prototype.fabric.cores.usb\]$/,/^core = "usb0"$/d' weird.toml
    "$cli" build
    if LC_ALL=C grep -aq 'Diretta' "$elf.bin"; then
        echo 'ERROR: USB reset hook remained after removing usb0' >&2
        exit 1
    fi
    "$cli" board config | grep -q 'boot = "ag32-usb-sram"'
    grep -q 'weirdo flash' README.md
    "$cli" erase >"$tmp/erase-usb.log" 2>&1 && exit 1 || true
    grep -q 'USB loader stays installed' "$tmp/erase-usb.log"
    "$cli" flash --replace-bootloader >"$tmp/usb-replace.log" 2>&1 && exit 1 || true
    grep -q 'requires a Diretta ag32-flash' "$tmp/usb-replace.log"
    # Existing explicit SWD environments retain their original transport.
    sed -i.bak 's/^executor = "none"$/executor = "none"\
boot = "ag32-dap-sram"/' weird.toml
    cp weird.toml "$tmp/base.toml"
    cp src/main.rs "$tmp/base-main.rs"

    # Refusals happen before the probe is reached.
    "$cli" run >"$tmp/run.log" 2>&1 && exit 1 || true
    grep -q 'this AG32 project has no console' "$tmp/run.log"
    "$cli" flash >"$tmp/flash.log" 2>&1 && exit 1 || true
    grep -q 'no persistent recovery path' "$tmp/flash.log"
    "$cli" info flash >"$tmp/info.log" 2>&1 && exit 1 || true
    grep -q 'no serial flash agent' "$tmp/info.log"

    "$cli" run --no-monitor | grep -q 'AG32 RISC-V running'
    "$cli" info | grep -q 'DEVICE_ID = 0x40200001'
    if DEVICE=00000000 "$cli" run --no-monitor >"$tmp/bad.log" 2>&1; then
        echo 'ERROR: AG32 accepted a mismatched device' >&2
        exit 1
    fi
    grep -q 'not an AG32' "$tmp/bad.log"

    # Fabric: the design is generated and handed to ag32-fabric, its image is
    # staged with the program, and a refused image stops the run.
    cat >>weird.toml <<'END'

[env.prototype.fabric.cores.led]
core = "blink"
pins = { out = "IO18" }

[env.prototype.fabric.cores.dim]
core = "pwm"
pins = { out = "IO7" }
END
    sed -i.bak 's/let _ = board::init();/let mut board = board::init(); board.fabric.dim.set(1000, 500);/' src/main.rs
    "$cli" build 2>&1 | grep -q 'Fabric image: '
    "$cli" run --no-monitor | grep -q 'Fabric configured, clocked from its PLL'
    if FABRIC_STATUS=00000040 "$cli" run --no-monitor >"$tmp/refused.log" 2>&1; then
        echo 'ERROR: AG32 accepted a refused fabric image' >&2
        exit 1
    fi
    grep -q 'fabric image was not accepted' "$tmp/refused.log"

    # Flash boot: the same project links for flash, refuses an SRAM run, and
    # reaches no target without an OpenOCD.
    sed -i.bak 's/boot = "ag32-dap-sram"/boot = "ag32-flash"/' weird.toml
    "$cli" build 2>&1 | grep -q 'flash bytes for diretta'
    "$cli" run --no-monitor >"$tmp/flashrun.log" 2>&1 && exit 1 || true
    grep -q 'boots from flash' "$tmp/flashrun.log"
    "$cli" flash >"$tmp/swd-refused.log" 2>&1 && exit 1 || true
    grep -q -- '--replace-bootloader' "$tmp/swd-refused.log"
    "$cli" erase --yes >"$tmp/full-refused.log" 2>&1 && exit 1 || true
    grep -q -- '--all --yes' "$tmp/full-refused.log"
    WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" flash --replace-bootloader >"$tmp/flash2.log" 2>&1 && exit 1 || true
    grep -q 'no AG32 OpenOCD' "$tmp/flash2.log"
    WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" erase >"$tmp/erase.log" 2>&1 && exit 1 || true
    grep -q 'pass --yes' "$tmp/erase.log"
    test ! -e "$tmp/no-openocd"

    # USB layouts must build from the exported SDK. Do not open any port.
    sed -i.bak 's/boot = "ag32-flash"/boot = "ag32-usb"/' weird.toml
    "$cli" build 2>&1 | grep -q 'flash bytes for diretta'
    sed -i.bak 's/boot = "ag32-usb"/boot = "ag32-usb-sram"/' weird.toml
    "$cli" build 2>&1 | grep -q 'SRAM bytes for diretta'
    # Explicit polling also works alongside the automatic reset handler.
    cat >>weird.toml <<'END'
[env.prototype.fabric.cores.usb]
core = "usb0"
END
    sed '/fn main()/,/^}/ {
        s/let _ = board::init();/let mut usb = board::init().fabric.usb;/
        s/core::hint::spin_loop();/usb.poll();/
    }' "$tmp/base-main.rs" >src/main.rs
    "$cli" build
    LC_ALL=C grep -aq 'Diretta' "$elf.bin"
    if "$cli" --board aria bootloader --install >"$tmp/wrong-board.log" 2>&1; then
        echo 'ERROR: accepted a Diretta loader install on Aria' >&2
        exit 1
    fi
    grep -q 'use `weirdo --board diretta bootloader`' "$tmp/wrong-board.log"
    "$cli" --board diretta bootloader >"$tmp/usb-loader.log" 2>&1
    grep -q 'Built the Diretta USB loader' "$tmp/usb-loader.log"

    # Autonomous external clocks share the board resolver and bundled SDK.
    cp "$tmp/base.toml" weird.toml
    cp "$tmp/base-main.rs" src/main.rs
    mkdir -p fabric
    cat >fabric/count.v <<'END'
module count(input clk, output lo);
  reg [7:0] n = 0;
  always @(posedge clk) n <= n + 1'b1;
  assign lo = n[0];
endmodule
END
    cat >>weird.toml <<'END'

[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 500000 }
lut_adders = true
[env.prototype.fabric.cores.count]
source = "fabric/count.v"
module = "count"
outputs = { lo = "IO14" }
END
    # The old engine fails capability discovery before any probe access.
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-clock.log" 2>&1; then
        echo 'ERROR: external clock accepted an old engine' >&2
        exit 1
    fi
    grep -q 'does not support the PIN21 external clock' "$tmp/old-clock.log"
    cat >"$WEIRDO_AG32_FABRIC/bin/ag32-fabric" <<'END'
#!/bin/sh
set -eu
if [ "$1" = --capabilities ]; then
    echo '{"format":1,"pin_clock":{"device":"AGRV2KQ32","pin":21,"max_hz":500000}}'
    exit 0
fi
[ "$1" = build ]
grep -q '"pin_clock_hz": 500000' "$2"
grep -q '"sysclk_mhz": 10' "$2"
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
grep -q 'AG32_PIN_CLKBUF0 external_clock_buffer' "$dir/top.v"
grep -q '^set_io pin_clock PIN_21$' "$dir/board.pcf"
cp "$TEST_FABRIC" "$dir/fabric.bin"
END
    "$cli" run --no-monitor | grep -q 'autonomous cores use the external PIN21 clock'
    # Pin-clock support alone must not silently accept the registered gate.
    unset WEIRDO_TEST_DIRECT_GATE
    sed -i.bak 's/max_hz = 500000/max_hz = 500000, enable = "IO5"/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-gate.log" 2>&1; then
        echo 'ERROR: registered clock enable accepted a pin-only engine' >&2
        exit 1
    fi
    grep -q 'does not support the PIN21 external clock' "$tmp/old-gate.log"
    cat >"$WEIRDO_AG32_FABRIC/bin/ag32-fabric" <<'END'
#!/bin/sh
set -eu
if [ "$1" = --capabilities ]; then
    if [ -n "${WEIRDO_TEST_DIRECT_GATE:-}" ]; then
        echo '{"format":1,"pin_clock":{"device":"AGRV2KQ32","pin":21,"max_hz":500000,"registered_enable_pin":5,"combinational_enable_pin":5,"single_clock_buffers":[0,1,2,3,4]}}'
    else
        echo '{"format":1,"pin_clock":{"device":"AGRV2KQ32","pin":21,"max_hz":500000,"registered_enable_pin":5,"single_clock_buffers":[0,1,2,3,4]}}'
    fi
    exit 0
fi
[ "$1" = build ]
grep -q '"pin_clock_hz": 500000' "$2"
if grep -q '"pin_clock2_buffer"' "$2"; then
    dir=$(dirname "$2")
    grep -q '"pin_clock_buffer": 4' "$2"
    grep -q '^set_io pin_clock2 PIN_5$' "$dir/board.pcf"
    grep -q 'AG32_PIN_CLKBUF1 second_clock_buffer' "$dir/top.v"
    echo "$dir" >"$WEIRDO_AG32_FABRIC/pair-build"
    cp "$TEST_FABRIC" "$dir/fabric.bin"
    exit 0
fi
grep -q '"pin_clock_enable": 5' "$2"
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
grep -q '.ENA(pin_clock_enable)' "$dir/top.v"
grep -q '^set_io pin_clock_enable PIN_5$' "$dir/board.pcf"
if [ -n "${WEIRDO_TEST_DIRECT_GATE:-}" ]; then
    grep -q '"pin_clock_enable_mode": "combinational"' "$2"
    echo "$dir" >"$WEIRDO_AG32_FABRIC/direct-build"
else
    if grep -q '"pin_clock_enable_mode"' "$2"; then exit 1; fi
    echo "$dir" >"$WEIRDO_AG32_FABRIC/registered-build"
fi
cp "$TEST_FABRIC" "$dir/fabric.bin"
END
    "$cli" run --no-monitor | grep -q 'autonomous cores use the external PIN21 clock'
    # A gate-capable 500 kHz engine must refuse the wider rate before upload.
    sed -i.bak 's/max_hz = 500000/max_hz = 6000000/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-rate.log" 2>&1; then
        echo 'ERROR: fast external clock accepted a slower engine' >&2
        exit 1
    fi
    grep -q 'at 6000000 Hz. Its advertised limit is 500000 Hz' "$tmp/old-rate.log"
    sed -i.bak 's/500000/6000000/g' "$WEIRDO_AG32_FABRIC/bin/ag32-fabric"
    "$cli" run --no-monitor | grep -q 'autonomous cores use the external PIN21 clock'
    # A mode change keeps the wrapper and constraints identical. It must
    # still negotiate the capability and build a distinct cached image.
    sed -i.bak 's/enable = "IO5"/enable = "IO5", enable_mode = "combinational"/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-mode.log" 2>&1; then
        echo 'ERROR: combinational clock enable accepted a registered-only engine' >&2
        exit 1
    fi
    grep -q 'lacks combinational IO5 gating' "$tmp/old-mode.log"
    export WEIRDO_TEST_DIRECT_GATE=1
    "$cli" run --no-monitor | grep -q 'combinational IO5 gating on PIN21'
    test -s "$WEIRDO_AG32_FABRIC/direct-build"
    test -s "$WEIRDO_AG32_FABRIC/registered-build"
    if cmp -s "$WEIRDO_AG32_FABRIC/direct-build" "$WEIRDO_AG32_FABRIC/registered-build"; then
        echo 'ERROR: gate modes shared one fabric cache entry' >&2
        exit 1
    fi
    sed -i.bak 's/enable = "IO5"/enable = "IO5", buffer = 4/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-buffer.log" 2>&1; then
        echo 'ERROR: alternate gate accepted an engine with ungated buffers only' >&2
        exit 1
    fi
    grep -q 'lacks IO5 gating on PIN21 buffer 4' "$tmp/old-buffer.log"
    sed -i.bak 's/"single_clock_buffers"/"gated_buffers":[0,1,2,3,4],"single_clock_buffers"/' "$WEIRDO_AG32_FABRIC/bin/ag32-fabric"
    "$cli" run --no-monitor | grep -q 'buffer 4 and combinational IO5 gating'
    alternate=$(cat "$WEIRDO_AG32_FABRIC/direct-build")
    grep -q '"pin_clock_buffer": 4' "$alternate/request.json"
    sed -i.bak 's/, enable_mode = "combinational"//' weird.toml
    unset WEIRDO_TEST_DIRECT_GATE
    "$cli" run --no-monitor | grep -q 'buffer 4 and registered IO5 gating'
    registered=$(cat "$WEIRDO_AG32_FABRIC/registered-build")
    test "$registered" != "$alternate"
    grep -q '"pin_clock_buffer": 4' "$registered/request.json"
    # Changing only the second physical buffer must invalidate the cache.
    sed -i.bak 's/enable = "IO5"/second = "IO5", second_buffer = 0/' weird.toml
    cat >fabric/count.v <<'END'
module count(input clk, input clk2, output lo);
  reg a = 0, b = 0;
  always @(posedge clk) a <= ~a;
  always @(posedge clk2) b <= ~b;
  assign lo = a ^ b;
endmodule
END
    sed -i.bak 's/"single_clock_buffers"/"second_pin":5,"single_clock_buffers"/' "$WEIRDO_AG32_FABRIC/bin/ag32-fabric"
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/old-pair.log" 2>&1; then
        echo 'ERROR: accepted an engine missing independent clock buffer selection' >&2
        exit 1
    fi
    grep -q 'lacks independent PIN21 and IO5 buffers 4 and 0' "$tmp/old-pair.log"
    sed -i.bak 's/"single_clock_buffers"/"independent_clock_buffers":[0,1,2,3,4],"single_clock_buffers"/' "$WEIRDO_AG32_FABRIC/bin/ag32-fabric"
    "$cli" run --no-monitor | grep -q 'independent PIN21 and IO5 clocks on buffers 4 and 0'
    pair=$(cat "$WEIRDO_AG32_FABRIC/pair-build")
    grep -q '"pin_clock2_buffer": 0' "$pair/request.json"
    sed -i.bak 's/second_buffer = 0/second_buffer = 2/' weird.toml
    "$cli" run --no-monitor | grep -q 'on buffers 4 and 2'
    other=$(cat "$WEIRDO_AG32_FABRIC/pair-build")
    test "$pair" != "$other"
    grep -q '"pin_clock2_buffer": 2' "$other/request.json"
    cd "$tmp"
    mv project 'relocated clock project'
    cd 'relocated clock project'
    "$cli" build 2>&1 | grep -q 'Fabric image: '
    sed -i.bak 's/boot = "ag32-dap-sram"/boot = "ag32-flash"/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/clock-flash.log" 2>&1; then
        echo 'ERROR: external clock accepted unqualified persistent boot' >&2
        exit 1
    fi
    grep -q 'external_clock only works in programs that run from RAM' "$tmp/clock-flash.log"
)
