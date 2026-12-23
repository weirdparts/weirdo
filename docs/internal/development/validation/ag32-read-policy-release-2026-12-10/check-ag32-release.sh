#!/bin/sh
set -eu
cd "$(git rev-parse --show-toplevel)"
cli=/tmp/ag32-release-1210-r2/weirdo-tested
"$cli" board check board-definitions/diretta.toml

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
project="$tmp/project"
"$cli" init "$project" --board diretta --runtime rust
(
    cd "$project"
    "$cli" build
    elf="target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app"
    test -s "$elf"
    test -s "$elf.bin"
    cp weird.toml "$tmp/base.toml"
    cp src/main.rs "$tmp/base-main.rs"

    # The fabric toolchain and OpenOCD are stand-ins: a fake ag32-fabric
    # release that checks the design it is handed, and a fake OpenOCD that
    # answers like an AG32.
    export WEIRDO_AG32_FABRIC="$tmp/ag32-fabric" WEIRDO_AG32_OPENOCD="$tmp/openocd"
    mkdir -p "$WEIRDO_AG32_FABRIC/bin" "$WEIRDO_AG32_FABRIC/data/chipdb"
    cat >"$WEIRDO_AG32_FABRIC/bin/ag32-fabric" <<'END'
#!/bin/sh
[ "$1" = build ] || exit 2
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
grep -q 'weird_pwm core_dim(.clk(clk), .bus_we(bus_write & (bus_core == 3.d0))' "$dir/top.v"
grep -q '^set_io led_out PIN_18$' "$dir/board.pcf"
head -c 99944 /dev/zero >"$dir/fabric.bin"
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
    WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" flash >"$tmp/flash2.log" 2>&1 && exit 1 || true
    grep -q 'no AG32 OpenOCD' "$tmp/flash2.log"
    WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" erase >"$tmp/erase.log" 2>&1 && exit 1 || true
    grep -q 'pass --yes' "$tmp/erase.log"
    test ! -e "$tmp/no-openocd"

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
head -c 99944 /dev/zero >"$dir/fabric.bin"
END
    "$cli" run --no-monitor | grep -q 'autonomous cores use the external PIN21 clock'
    # Pin-clock support alone must not silently accept the registered gate.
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
    echo '{"format":1,"pin_clock":{"device":"AGRV2KQ32","pin":21,"max_hz":500000,"registered_enable_pin":5}}'
    exit 0
fi
[ "$1" = build ]
grep -q '"pin_clock_hz": 500000' "$2"
grep -q '"pin_clock_enable": 5' "$2"
dir=$(sed -n 's/^  "directory": "\(.*\)",$/\1/p' "$2")
grep -q '.ENA(pin_clock_enable)' "$dir/top.v"
grep -q '^set_io pin_clock_enable PIN_5$' "$dir/board.pcf"
head -c 99944 /dev/zero >"$dir/fabric.bin"
END
    "$cli" run --no-monitor | grep -q 'autonomous cores use the external PIN21 clock'
    cd "$tmp"
    mv project 'relocated clock project'
    cd 'relocated clock project'
    "$cli" build 2>&1 | grep -q 'Fabric image: '
    sed -i.bak 's/boot = "ag32-dap-sram"/boot = "ag32-flash"/' weird.toml
    if WEIRDO_AG32_OPENOCD="$tmp/no-openocd" "$cli" run --no-monitor >"$tmp/clock-flash.log" 2>&1; then
        echo 'ERROR: external clock accepted unqualified persistent boot' >&2
        exit 1
    fi
    grep -q 'external-clock fabric currently requires SRAM boot' "$tmp/clock-flash.log"
)

echo "PASS: AG32 host dispatch, SDK, relocation and refusal checks"
