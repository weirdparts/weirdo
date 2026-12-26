#!/bin/sh
# Build-only CH32 coverage. No USB device is opened and no flash is changed.
set -eu
cd "$(dirname "$0")/.."
cargo test --locked -p weird-hal-wch --features pioc
# Each X035 part with its feature sets, linted for the bare-metal target.
ch32_target=riscv32imc-unknown-none-elf
if ! rustup target list --installed 2>/dev/null | grep -qx "$ch32_target"; then
    echo "Install the CH32 target: rustup target add $ch32_target" >&2
    exit 1
fi
for chip in ch32x035g8u6 ch32x035c8t6; do
    for features in "$chip,rt" "$chip,usb,panic-handler" "$chip,usb,embassy-time-driver,gpio-irq,buffered-uart" "$chip,usb,async-exti" "$chip,usb,usbpd"; do
        cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$features" -- -D warnings
    done
done
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035g8u6,analog,irq,storage -- -D warnings
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035c8t6,analog,irq,storage,i2c,spi -- -D warnings
if cargo build --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035g8u6,i2c 2>/dev/null; then
    echo 'ERROR: QFN28 FFI accepted the i2c feature' >&2
    exit 1
fi
if cargo build --locked -p weird-hal --target "$ch32_target" --no-default-features --features ch32x035g8u6,ch32x035c8t6 2>/dev/null; then
    echo 'ERROR: two CH32X035 parts were selected together' >&2
    exit 1
fi
cargo test --locked --manifest-path crates/weirdo/helpers/wch/Cargo.toml
cargo build --locked -p weirdo
work=$(mktemp -d)
# Keep the tested executable and its embedded SDK stable during other checks.
cp target/debug/weirdo "$work/weirdo"
cli="$work/weirdo"
trap 'rm -rf "$work"' EXIT HUP INT TERM
for runtime in rust embassy; do
    "$cli" init "$work/$runtime" --custom --chip ch32x035g8u6 --runtime "$runtime"
    mv "$work/$runtime" "$work/relocated $runtime"
    (
        cd "$work/relocated $runtime"
        "$cli" sync
        "$cli" build
        app=target/weirdo/prototype/riscv32imc-unknown-none-elf/release/app
        test -s "$app"
        # The pin recorder and the debugger are only in programs that ask for them.
        if grep -qE 'weird_capture_filled|weird_debug_entry' "$app"; then
            echo 'ERROR: the pin recorder or the debugger is in a normal program' >&2
            exit 1
        fi
        sed -i.bak 's/^\[env.prototype\]$/&\ncapture = true/' weird.toml
        "$cli" build
        grep -q weird_capture_filled "$app"
        sed -i.bak 's/^size = 28672$/size = 61440/' weird.toml
        "$cli" build --debug
        app=target/weirdo/prototype/debug/riscv32imc-unknown-none-elf/release/app
        grep -q weird_capture_filled "$app"
        grep -q weird_debug_entry "$app"
    )
    rm -rf "$work/relocated $runtime"
done
# A UART-console custom board: manual ROM entry, generated blocking console.
"$cli" init "$work/uart" --custom --chip ch32x035g8u6 --runtime rust
(
    cd "$work/uart"
    cat > boards/custom.toml <<'BOARD'
schema = 1
id = "uart-board"
chip = "ch32x035g8u6"
recovery = "swd"

[upload]
reset = "manual-isp"

[console]
peripheral = "usart2"
tx = "PA2"
rx = "PA3"
baud = 115200
BOARD
    cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use core::fmt::Write;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let mut console = board::uart_console(p.USART2, p.PA3, p.PA2);
    let mut byte = [0];
    let _ = writeln!(console, "uart console at {} baud", board::CONSOLE_BAUD);
    loop {
        if console.blocking_read(&mut byte).is_ok() {
            let _ = console.blocking_write(&byte);
        }
    }
}
RUST
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build
    # The debugger talks over the USB console.
    if "$cli" build --debug; then
        echo 'ERROR: --debug was accepted without a USB console' >&2
        exit 1
    fi
)
# Experimental Arduino from the example board, in a path with spaces.
"$cli" init "$work/arduino app" --custom --from "$PWD/examples/ch32x035/boards/splitflap-module.toml" --runtime arduino
(
    cd "$work/arduino app"
    grep -q '^framework = "arduino"' weird.toml
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
)
# A sketch with a PIOC program beside it, and the tools that it can ask for.
"$cli" init "$work/pioc" --board logica --runtime arduino
cat board-definitions/logica-pioc.toml >> "$work/pioc/boards/logica.toml"
programs="$PWD/crates/weird-pioc-programs/programs"
cp "$programs/wave.rs" "$work/pioc/src/wave.rs"
cp "$programs/wave.cpp" "$work/pioc/src/main.cpp"
(
    cd "$work/pioc"
    "$cli" sync
    "$cli" build
    app=target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino
    if grep -qE 'weird_live_request|weird_tool_reply' "$app"; then
        echo 'ERROR: a tool of the IDE is in a normal sketch' >&2
        exit 1
    fi
    sed -i.bak 's/^\[env.prototype\]$/&\nlive = true/' weird.toml
    "$cli" build
    grep -q weird_live_request "$app"
    sed -i.bak 's/^live = true$/&\ncapture = true/' weird.toml
    "$cli" build --debug
    app=target/weirdo/prototype/debug/riscv32imc-unknown-none-elf/release/arduino
    for tool in weird_live_request weird_capture_filled weird_debug_entry; do
        grep -q "$tool" "$app"
    done
    # The other programs of the IDE, with commands and queues.
    for sketch in "$programs"/*.cpp; do
        name=$(basename "$sketch" .cpp)
        cp "$programs/$name.rs" src/
        cp "$sketch" src/main.cpp
        "$cli" build
        [ "$name" = wave ] || rm "src/$name.rs"
    done
    cp "$programs/wave.cpp" src/main.cpp
    # A mistake names its place in the program.
    sed -i.bak 's/IO0.toggle/IO0.togle/' src/wave.rs
    if "$cli" build 2> wrong.log; then
        echo 'ERROR: a PIOC program with a mistake was built' >&2
        exit 1
    fi
    grep -q 'src/wave.rs:[0-9]*:[0-9]*: error:' wrong.log
)
rm -rf "$work/pioc"
# Every Arduino binding plus LittleFS, on a whole-chip application layout.
"$cli" init "$work/arduino full" --custom --chip ch32x035g8u6 --runtime arduino
(
    cd "$work/arduino full"
    sed -i.bak 's/^size = 28672$/size = 61440/' weird.toml
    printf '[env.prototype.flash.filesystem]\noffset = 61440\nsize = 2048\n' >> weird.toml
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <LittleFS.h>
#include <weird/Storage.h>
#include <weird/Uart.h>

static volatile unsigned edges;
static void onEdge() { edges++; }
static weird::Uart uart;
static LittleFSFS files;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    uart.begin(2, 2, 3, 115200);
    attachInterrupt(0, onEdge, CHANGE);
    if (files.begin() || (files.format() && files.begin())) {
        File f = files.open("/boots", FILE_APPEND);
        f.print('.');
        f.close();
    }
}

void loop() {
    analogWrite(36, analogRead(1) >> 2);
    uint8_t byte;
    if (uart.read(&byte, 1).value)
        Serial.write(byte);
    Serial.println(edges);
    delay(100);
}
SKETCH
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
    # The same pinned LittleFS on the host, with the CH32 256-byte geometry.
    lfs=$(find "${WEIRDO_HOME:-$HOME/.weirdo}/toolchains/2026.11.02" -path '*micropython/lib/littlefs' -type d | head -n 1)
    cc -O1 -DLFS2_NO_DEBUG -DLFS2_NO_WARN -DLFS2_NO_ERROR -DLFS2_NO_MALLOC -I "$lfs" \
        "$OLDPWD/docs/internal/development/runtime-probes/ch32-littlefs-geometry.c" \
        "$lfs/lfs2.c" "$lfs/lfs2_util.c" -o "$work/littlefs-geometry"
    "$work/littlefs-geometry"
)
# Every supported runtime on each CH32 catalog board.
for board in logica ch32-pico; do
    for runtime in rust embassy arduino; do
        "$cli" init "$work/$board $runtime" --board "$board" --runtime "$runtime"
        (
            cd "$work/$board $runtime"
            "$cli" board check "boards/$board.toml"
            if [ "$board" = logica ] && [ "$runtime" = arduino ]; then
                (cd "$work" && "$cli" --board logica board config) > "$work/standalone.toml"
                "$cli" board config > "$work/project.toml"
                cmp "$work/standalone.toml" "$work/project.toml"
            fi
            "$cli" sync
            "$cli" build
            test -s "target/weirdo/prototype/riscv32imc-unknown-none-elf/release/$([ "$runtime" = arduino ] && echo arduino || echo app)"
        )
    done
done
# Every LQFP48 Arduino binding: Wire on the board's I2C1 route, SPI1, a
# remapped USART, EXTI line 17 and raw storage on the catalog layout. The
# flash-budget block at the end adds LittleFS.
"$cli" init "$work/pico arduino full" --board ch32-pico --runtime arduino
(
    cd "$work/pico arduino full"
    grep -q '^size = 2048$' weird.toml
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <SPI.h>
#include <Wire.h>
#include <weird/Storage.h>
#include <weird/Uart.h>

static volatile unsigned edges;
static void onEdge() { edges++; }
static weird::Uart uart;
static weird::Storage storage;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    pinMode(WEIRD_PIN_STATUS_LED, OUTPUT);
    uart.begin(2, 15, 16, 115200);
    attachInterrupt(17, onEdge, CHANGE);
    Wire.begin();
    SPI.begin();
    uint8_t boots = 0;
    if (storage.begin() == WEIRD_OK && storage.read(0, &boots, 1) == WEIRD_OK) {
        Serial.println(boots);
    }
}

void loop() {
    Wire.beginTransmission(0x3c);
    Wire.write(uint8_t(0));
    Wire.endTransmission(false);
    Wire.requestFrom(0x3c, 2);
    while (Wire.available())
        Serial.write(Wire.read());
    SPI.beginTransaction(SPISettings(4000000, MSBFIRST, SPI_MODE0));
    Serial.println(SPI.transfer(0xa5));
    SPI.endTransaction();
    analogWrite(6, analogRead(WEIRD_PIN_VBUS_SENSE) >> 2);
    uint8_t byte;
    if (uart.read(&byte, 1).value)
        Serial.write(byte);
    Serial.println(edges);
    digitalWrite(WEIRD_PIN_STATUS_LED, !digitalRead(WEIRD_PIN_STATUS_LED));
    delay(100);
}
SKETCH
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
)
# A custom board copied from the catalog keeps a buildable Arduino default.
"$cli" init "$work/pico copy" --custom --from ch32-pico --runtime arduino
(
    cd "$work/pico copy"
    grep -q '^size = 40960$' weird.toml
    "$cli" sync
    "$cli" build
)
# An LQFP48 custom board with a remapped UART console and an I2C helper.
"$cli" init "$work/lqfp uart" --custom --chip ch32x035c8t6 --runtime rust
(
    cd "$work/lqfp uart"
    cat > boards/custom.toml <<'BOARD'
schema = 1
id = "lqfp-uart-board"
chip = "ch32x035c8t6"
recovery = "swd"

[upload]
reset = "manual-isp"

[console]
peripheral = "usart2"
tx = "PA15"
rx = "PA16"
baud = 115200

[buses.i2c1]
scl = "PA13"
sda = "PA14"
frequency_hz = 400000
BOARD
    cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use core::fmt::Write;
use weird_hal::embedded_hal::i2c::I2c as _;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let mut console = board::uart_console(p.USART2, p.PA16, p.PA15);
    let mut bus = board::i2c1(p.I2C1, p.PA13, p.PA14);
    let mut id = [0];
    let _ = bus.write_read(0x68, &[0x75], &mut id);
    let _ = writeln!(console, "id {:#04x} at {} baud", id[0], board::CONSOLE_BAUD);
    loop {}
}
RUST
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build
)
# The pico examples, from the checkout; usb-pd is the compact pd-sink.
cargo fmt --manifest-path examples/ch32-pico/Cargo.toml -- --check
(
    cd examples/ch32-pico
    "$cli" sync
    for env in board-io i2c-scan spi-loopback usb-pd; do
        WEIRDO_SDK="$OLDPWD" "$cli" --env "$env" build
        test -s "target/weirdo/$env/riscv32imc-unknown-none-elf/release/$env"
    done
)
# The hardware self-test sketch builds for each partition layout.
(
    cd docs/internal/development/runtime-probes/ch32-arduino-selftest
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" build
    WEIRDO_SDK="$OLDPWD" "$cli" build --env storage
)
# MicroPython stays refused, citing the size measurement.
for selection in "--custom --chip ch32x035g8u6" "--custom --chip ch32x035c8t6" "--board ch32-pico"; do
    # shellcheck disable=SC2086
    if "$cli" init "$work/micropython" $selection --runtime micropython > "$work/micropython.log" 2>&1; then
        echo "ERROR: CH32 MicroPython project was created for $selection" >&2
        exit 1
    fi
    grep -q '66362 bytes' "$work/micropython.log"
done
# The example custom board definition and its applications, from the checkout.
cargo fmt --manifest-path examples/ch32x035/Cargo.toml -- --check
(
    cd examples/ch32x035
    "$cli" board check boards/splitflap-module.toml
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" build
    test -s target/weirdo/usb-echo/riscv32imc-unknown-none-elf/release/usb-echo
)
# --- Arduino flash budget -------------------------------------------------
# The runtime is built with only the C ABI groups the sketch calls. The default
# sketch must not link I2C, SPI, ADC/PWM or storage; every LQFP48 binding plus
# LittleFS must fit the catalog's 60 KiB application partition.
nm=$(find "${WEIRDO_HOME:-$HOME/.weirdo}/toolchains/2026.11.02" -path '*/rustlib/*/bin/llvm-nm' | head -n 1)
(
    cd "$work/ch32-pico arduino"
    "$cli" build > "$work/budget-default.log" 2>&1
    grep -q '^Arduino C ABI groups: irq$' "$work/budget-default.log"
    "$nm" target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino > "$work/budget-default.nm"
    for symbol in weird_i2c_open weird_spi_open weird_adc_open weird_pwm_open weird_storage_open TwoWire; do
        if grep -q "$symbol" "$work/budget-default.nm"; then
            echo "ERROR: the default sketch links $symbol" >&2
            exit 1
        fi
    done
)
"$cli" init "$work/pico arduino littlefs" --board ch32-pico --runtime arduino
(
    cd "$work/pico arduino littlefs"
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <LittleFS.h>
#include <SPI.h>
#include <Wire.h>
#include <weird/Uart.h>

static volatile unsigned edges;
static void onEdge() { edges++; }
static weird::Uart uart;
static LittleFSFS files;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    pinMode(WEIRD_PIN_STATUS_LED, OUTPUT);
    uart.begin(2, 15, 16, 115200);
    attachInterrupt(17, onEdge, CHANGE);
    Wire.begin();
    SPI.begin();
    if (files.begin() || (files.format() && files.begin())) {
        File f = files.open("/boots", FILE_APPEND);
        f.print('.');
        f.close();
    }
}

void loop() {
    Wire.beginTransmission(0x3c);
    Wire.write(uint8_t(0));
    Wire.endTransmission(false);
    Wire.requestFrom(0x3c, 2);
    while (Wire.available())
        Serial.write(Wire.read());
    SPI.beginTransaction(SPISettings(4000000, MSBFIRST, SPI_MODE0));
    Serial.println(SPI.transfer(0xa5));
    SPI.endTransaction();
    analogWrite(6, analogRead(WEIRD_PIN_VBUS_SENSE) >> 2);
    uint8_t byte;
    if (uart.read(&byte, 1).value)
        Serial.write(byte);
    Serial.println(edges);
    digitalWrite(WEIRD_PIN_STATUS_LED, !digitalRead(WEIRD_PIN_STATUS_LED));
    delay(100);
}
SKETCH
    "$cli" build > "$work/budget-full.log" 2>&1 || { cat "$work/budget-full.log" >&2; exit 1; }
    grep -q '^Arduino C ABI groups: analog, i2c, irq, spi, storage$' "$work/budget-full.log"
    grep 'flash bytes' "$work/budget-full.log"
)
# I2C target mode is its own group: linked when begin(address) is called,
# and not into the controller-only sketch above.
"$cli" init "$work/pico arduino target" --board ch32-pico --runtime arduino
(
    cd "$work/pico arduino target"
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <Wire.h>

static volatile int received;
static void onReceive(int count) { received = count; }
static void onRequest() { Wire.write(uint8_t(0x5a)); }

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    Wire.onReceive(onReceive);
    Wire.onRequest(onRequest);
    Wire.begin(uint8_t(0x42));
}

void loop() {
    Serial.println(received);
    delay(500);
}
SKETCH
    "$cli" build > "$work/budget-target.log" 2>&1 || { cat "$work/budget-target.log" >&2; exit 1; }
    grep -q '^Arduino C ABI groups: i2c, i2c-target, irq$' "$work/budget-target.log"
    "$nm" -C target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino | grep -q 'i2c::irq::Target::new'
)
if "$nm" -C "$work/pico arduino littlefs/target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino" | grep -q 'i2c::irq::Target'; then
    echo 'ERROR: a controller-only Wire sketch links I2C target mode' >&2
    exit 1
fi
# The CH32 __udivdi3 against the host's division.
cc -O2 -DWEIRD_DIVIDE_TEST -DWEIRD_UDIVDI3=weird_udivdi3_test runtimes/arduino/core/Divide.c \
    docs/internal/development/runtime-probes/ch32-udivdi3.c -o "$work/udivdi3"
"$work/udivdi3"
# QFN28 has no I2C or SPI group to select.
(
    cd "$work/arduino full"
    "$cli" build > "$work/budget-qfn.log" 2>&1
    grep -q '^Arduino C ABI groups: analog, irq, storage$' "$work/budget-qfn.log"
)
# --- end Arduino flash budget ---------------------------------------------
# --- Timers: SysTick and TIM2 time drivers, TIM2 PWM, complementary PWM ------
for chip in ch32x035g8u6 ch32x035c8t6; do
    cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$chip,usb,time-driver-tim2" -- -D warnings
done
(
    cd examples/ch32-pico
    WEIRDO_SDK="$OLDPWD" "$cli" --env motor-pwm build
    test -s target/weirdo/motor-pwm/riscv32imc-unknown-none-elf/release/motor-pwm
    # usb-pd-engine (the usbpd crate) keeps time on TIM2; the other examples,
    # including the compact-sink usb-pd, use SysTick.
    WEIRDO_SDK="$OLDPWD" "$cli" --env usb-pd-engine build
    nm target/weirdo/usb-pd-engine/riscv32imc-unknown-none-elf/release/usb-pd-engine > "$work/usb-pd.sym"
    if grep -q ' __qingke_rt_SysTick$' "$work/usb-pd.sym" || ! grep -q ' __qingke_rt_TIM2_CC$' "$work/usb-pd.sym"; then
        echo 'ERROR: the usb-pd-engine example does not keep time on TIM2' >&2
        exit 1
    fi
    nm target/weirdo/usb-pd/riscv32imc-unknown-none-elf/release/usb-pd | grep -q ' __qingke_rt_SysTick$'
    nm target/weirdo/motor-pwm/riscv32imc-unknown-none-elf/release/motor-pwm | grep -q ' __qingke_rt_SysTick$'
)
cargo fmt --manifest-path docs/internal/development/runtime-probes/ch32-pico-timers/Cargo.toml -- --check
(
    cd docs/internal/development/runtime-probes/ch32-pico-timers
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" --env rust build
    WEIRDO_SDK="$OLDPWD" "$cli" --env arduino build
    nm target/weirdo/arduino/riscv32imc-unknown-none-elf/release/arduino | grep -q ' __qingke_rt_SysTick$'
)
# ---- Clocks and low power -------------------------------------------------
# Reduced HCLK from [clocks] cpu_hz, the power API in an application, the
# refused clock combinations and both power self-tests. Build-only.
"$cli" init "$work/clock8" --custom --chip ch32x035g8u6 --runtime rust
(
    cd "$work/clock8"
    cat > boards/custom.toml <<'BOARD'
schema = 1
id = "clock8-board"
chip = "ch32x035g8u6"
recovery = "swd"

[upload]
reset = "manual-isp"

[console]
peripheral = "usart2"
tx = "PA2"
rx = "PA3"
baud = 115200

[clocks]
cpu_hz = 8000000
BOARD
    cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use core::fmt::Write;
use weird_hal::power::{self, Edge, PvdLevel, Wake};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let mut console = board::uart_console(p.USART2, p.PA3, p.PA2);
    let _button = weird_hal::chip::gpio::Input::new(p.PA0, weird_hal::chip::gpio::Pull::Up);
    let wake = Wake::new().pin(0, Edge::Falling).and_then(|w| w.after_ms(60_000)).unwrap();
    loop {
        let low = power::vdd_below(PvdLevel::V3_0);
        let reason = power::stop(&wake).map(|r| r.0).unwrap_or(0);
        let _ = writeln!(console, "{} Hz low={low} wake={reason:#x}", board::CPU_HZ);
        power::sleep();
    }
}
RUST
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build
    grep -q 'Hpre::DIV6' target/weirdo/prototype/riscv32imc-unknown-none-elf/release/build/*/out/board.rs
)
"$cli" init "$work/clock24" --custom --chip ch32x035c8t6 --runtime embassy
(
    cd "$work/clock24"
    cat > boards/custom.toml <<'BOARD'
schema = 1
id = "clock24-board"
chip = "ch32x035c8t6"
recovery = "swd"

[console]
peripheral = "none"
baud = 115200

[usb_pd]
max_mv = 5000

[clocks]
cpu_hz = 24000000

[pins.led]
pin = "PB3"
active_high = true
BOARD
    cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use weird_hal::{
    chip::gpio::{Level, Output, Speed},
    power::{self, Wake},
    time::Timer,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut led = Output::new(board::pin!(p, led), Level::Low, Speed::default());
    loop {
        led.toggle();
        Timer::after_millis(500).await;
        let _ = power::standby(&Wake::new().after_ms(2000).unwrap());
    }
}
RUST
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/app
)
# Clock combinations the hardware or the time driver cannot serve.
refuse_clock() {
    sed "s/^cpu_hz = 24000000\$/cpu_hz = $1/" "$work/clock24/boards/custom.toml" > "$work/refused.toml"
    if "$cli" board check "$work/refused.toml" > "$work/refused.log" 2>&1; then
        echo "ERROR: CH32 board with cpu_hz = $1 was accepted" >&2
        exit 1
    fi
    grep -q "$2" "$work/refused.log"
}
refuse_clock 12000000 'time driver'
refuse_clock 32000000 'divided by'
refuse_clock 16000000 'USB-PD'
sed -e 's/^peripheral = "none"$/peripheral = "usb-cdc"/' -e 's/^cpu_hz = 24000000$/cpu_hz = 8000000/' \
    -e '/^\[usb_pd\]$/,/^max_mv/d' "$work/clock24/boards/custom.toml" > "$work/usb8.toml"
printf '[usb]\nvid = 0x1209\npid = 0x0001\nsupply_mv = 3300\n' >> "$work/usb8.toml"
if "$cli" board check "$work/usb8.toml" > "$work/usb8.log" 2>&1; then
    echo 'ERROR: USB console accepted at 8 MHz' >&2
    exit 1
fi
grep -q 'needs HCLK = 48 MHz' "$work/usb8.log"
# The hardware self-tests for low power (Arduino) and clocks/BOOT wake (Rust).
for probe in ch32-power-selftest ch32-clock-selftest; do
    (
        cd "docs/internal/development/runtime-probes/$probe"
        "$cli" sync
        WEIRDO_SDK="$OLDPWD" "$cli" build
    )
done
cargo fmt --manifest-path docs/internal/development/runtime-probes/ch32-clock-selftest/Cargo.toml -- --check
# --- Analog front end: op-amps, comparators, touch keys (build-only) ---
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035g8u6,analog-front -- -D warnings
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035c8t6,analog,analog-front,irq,storage,i2c,spi -- -D warnings
if cargo check --locked -p weird-hal-ffi --target riscv32imac-unknown-none-elf --features d121bav,analog-front 2>/dev/null; then
    echo 'ERROR: D121 FFI accepted the analog-front feature' >&2
    exit 1
fi
analog_sketch='#include <Arduino.h>
#include <weird/Comparator.h>
#include <weird/OpAmp.h>
#include <weird/TouchKey.h>

static volatile unsigned edges;
static void onEdge() { edges++; }
static weird::OpAmp amp;
static weird::Comparator comparator;
static weird::TouchKey key;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    amp.begin(2, 7, WEIRD_NO_PIN, 4, 8);
    comparator.begin(1, 0, COMPARATOR_NEGATIVE, true);
    comparator.attach(onEdge, weird::Comparator::Rising);
    key.begin(2);
    key.configure(60, 3);
}

void loop() {
    Serial.println(amp.read().value);
    Serial.println(comparator.read().value + edges);
    Serial.println(key.touched().value);
    Serial.println(touchRead(5));
    delay(100);
}'
# CMP1's inverting input: PA23 on LQFP48, PC3 on QFN28.
for board in "--board ch32-pico:23" "--custom --chip ch32x035g8u6:67"; do
    selection=${board%:*}
    # shellcheck disable=SC2086
    "$cli" init "$work/analog" $selection --runtime arduino
    (
        cd "$work/analog"
        printf '#define COMPARATOR_NEGATIVE %s\n%s\n' "${board##*:}" "$analog_sketch" > src/main.cpp
        # The QFN28 scaffold's 28 KiB partition is too small for every binding.
        sed -i.bak 's/^size = 28672$/size = 61440/' weird.toml
        "$cli" sync
        "$cli" build
        test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
    )
    rm -rf "$work/analog"
done
(
    cd examples/ch32-pico
    WEIRDO_SDK="$OLDPWD" "$cli" --env analog build
    test -s target/weirdo/analog/riscv32imc-unknown-none-elf/release/analog
)
(
    cd docs/internal/development/runtime-probes/ch32-pico-selftest
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" --env analog build
)
# --- End analog front end ---
# --- Option bytes: PA21 as GPIO (build-only, no USB) -------------------------
# A local ch32-pico copy declaring reset_pin = "gpio" may assign PA21 in Rust
# and Arduino; without the declaration PA21 stays refused as the RST input.
for runtime in rust arduino; do
    "$cli" init "$work/pa21-$runtime" --custom --from ch32-pico --runtime "$runtime"
    (
        cd "$work/pa21-$runtime"
        cat >> boards/custom.toml <<'BOARD'

[pins.user_button]
pin = "PA21"
active_high = false
BOARD
        if "$cli" board check boards/custom.toml > "$work/pa21.log" 2>&1; then
            echo 'ERROR: PA21 was accepted without [option_bytes] reset_pin = "gpio"' >&2
            exit 1
        fi
        grep -q 'reset_pin = "gpio"' "$work/pa21.log"
        printf '\n[option_bytes]\nreset_pin = "gpio"\n' >> boards/custom.toml
        "$cli" board check boards/custom.toml
        if [ "$runtime" = rust ]; then
            cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use weird_hal::chip::gpio::{Input, Pull};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let button = Input::new(board::pin!(p, user_button), Pull::Up);
    let _console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    loop {
        core::hint::black_box(button.is_low());
    }
}
RUST
        else
            cat > src/main.cpp <<'CPP'
#include <Arduino.h>

void setup() {
    pinMode(WEIRD_PIN_USER_BUTTON, INPUT_PULLUP);
}

void loop() {
    Serial.println(digitalRead(WEIRD_PIN_USER_BUTTON));
    delay(100);
}
CPP
        fi
        "$cli" sync
        "$cli" build
    )
done
# --- Bus completeness: async I2C and SPI, SPI DMA, I2C target, SPI1 remap 2 ---
# The I2C1 interrupt engines, frame planner, SPI routes and DMA reach are host
# tests in `cargo test -p weird-hal-wch` above; board-config routes here.
cargo test --locked -p weird-board-config spi_routes
for chip in ch32x035g8u6 ch32x035c8t6; do
    for features in "$chip,rt,i2c-irq" "$chip,rt,async" "$chip,usb,embassy-time-driver,i2c-irq"; do
        cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$features" -- -D warnings
    done
done
# An LQFP48 board declaring SPI1 remap 2: board::spi1 with DMA awaited, and an
# I2C1 target on the remaining route.
"$cli" init "$work/lqfp buses" --custom --chip ch32x035c8t6 --runtime embassy
(
    cd "$work/lqfp buses"
    printf '\n[spi.spi1]\nsck = "PA11"\nmosi = "PA10"\nmiso = "PA9"\n' >> boards/custom.toml
    sed -i.bak 's/"usb", "panic-handler"\]/"usb", "panic-handler", "i2c-irq"]/' Cargo.toml
    grep -q '"i2c-irq"' Cargo.toml
    cat > src/main.rs <<'RUST'
#![no_std]
#![no_main]
use weird_hal::{embedded_hal_async::spi::SpiBus, i2c};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
fn receive(_: usize, _: &[u8]) {}
fn request(_: usize, reply: &mut [u8]) -> usize {
    reply[0] = 0x42;
    1
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut spi = board::spi1(p.SPI1, p.PA11, p.PA10, p.PA9).with_dma(p.DMA1_CH2, p.DMA1_CH3);
    let handler = i2c::Handler { receive, request, context: 0 };
    let _target = i2c::Target::new(p.I2C1, p.PA13.into(), p.PA14.into(), 0x42, handler);
    let mut bytes = [0u8; 64];
    loop {
        let _ = SpiBus::transfer_in_place(&mut spi, &mut bytes).await;
    }
}
RUST
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build
    # QFN28 does not bond remap 2.
    sed 's/chip = "ch32x035c8t6"/chip = "ch32x035g8u6"/' boards/custom.toml > "$work/qfn-spi.toml"
    if "$cli" board check "$work/qfn-spi.toml" > "$work/qfn-spi.log" 2>&1; then
        echo 'ERROR: QFN28 accepted SPI1 remap 2' >&2
        exit 1
    fi
    grep -q 'spi1 uses one of' "$work/qfn-spi.log"
)
# The no-wiring bus probes: Arduino (C ABI: SPI DMA, remap 2, Wire target)
# and Embassy (async SPI/I2C, Rust target API).
(
    cd docs/internal/development/runtime-probes/ch32-pico-buses
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" build
)
cargo fmt --manifest-path docs/internal/development/runtime-probes/ch32-pico-async/Cargo.toml -- --check
(
    cd docs/internal/development/runtime-probes/ch32-pico-async
    "$cli" sync
    WEIRDO_SDK="$OLDPWD" "$cli" build
    test -s target/weirdo/async-buses/riscv32imc-unknown-none-elf/release/async-buses
)
# --- end bus completeness ---

# --- USB classes and compact USB-PD sink -------------------------------------
# Composite HID/MIDI descriptors, HID report formats and the PD protocol engine
# on the host; the feature matrix on both parts; the pd-sink/usbpd interrupt
# conflict; the pico usb-pd, usb-pd-engine and usb-hid examples; and Arduino
# Keyboard, Mouse, MIDIUSB, weird::Gamepad and weird::UsbPd sketches. No USB
# device is opened.
cargo test --locked -p weird-hal-wch --features usb-hid,usb-midi,pd-sink
cargo test --locked -p weird-board-config ch32::
cargo test --locked -p weirdo foreign::ch32
for chip in ch32x035g8u6 ch32x035c8t6; do
    for features in "$chip,usb-hid" "$chip,usb-midi" "$chip,pd-sink" "$chip,usb-hid,usb-midi,pd-sink,panic-handler,gpio-irq,buffered-uart"; do
        cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$features" -- -D warnings
    done
done
# Sketch-driven runtimes enable each group alone as well.
for chip in ch32x035g8u6 ch32x035c8t6; do
    for group in usb-hid usb-midi pd-sink; do
        cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features "$chip,$group" -- -D warnings
    done
done
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035g8u6,analog,irq,storage,usb-hid,usb-midi,pd-sink -- -D warnings
cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features ch32x035c8t6,analog,irq,storage,i2c,spi,usb-hid,usb-midi,pd-sink -- -D warnings
if cargo build --locked -p weird-hal --target "$ch32_target" --no-default-features --features ch32x035c8t6,usb,pd-sink,usbpd 2>/dev/null; then
    echo 'ERROR: pd-sink and usbpd were both given the USBPD interrupt' >&2
    exit 1
fi
(
    cd examples/ch32-pico
    for env in usb-pd usb-pd-engine usb-hid; do
        WEIRDO_SDK="$OLDPWD" "$cli" --env "$env" build
        test -s "target/weirdo/$env/riscv32imc-unknown-none-elf/release/$env"
    done
)
"$cli" init "$work/pico usb" --board ch32-pico --runtime arduino
(
    cd "$work/pico usb"
    printf '\n[env.prototype.board_overrides.usb]\nhid = ["keyboard", "mouse", "consumer", "gamepad"]\nmidi = true\n' >> weird.toml
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <Keyboard.h>
#include <MIDIUSB.h>
#include <Mouse.h>
#include <weird/UsbHid.h>
#include <weird/UsbPd.h>

static weird::UsbPd pd;
static weird::Gamepad pad;
static weird::ConsumerControl media;
static void hardReset() { Serial.println("hard reset: VBUS is back at 5 V"); }

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    Keyboard.begin();
    Mouse.begin();
    pad.begin();
    media.begin();
    pd.begin();
    pd.onHardReset(hardReset);
    pd.request(WEIRD_USB_PD_MAX_MV, 1000);
}

void loop() {
    pd.poll();
    int c = Serial.read();
    if (c == 'k') Keyboard.print("Hi\n");
    if (c == 'm') Mouse.move(10, 0);
    pad.press(1);
    pad.send();
    media.write(0);
    MidiUSB.sendMIDI({0x09, 0x90, 60, 100});
    Serial.println(MidiUSB.read().header);
    Serial.println(pd.millivolts());
    Serial.println(Keyboard.getLedStatus());
    delay(500);
}
SKETCH
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
    # Each class header refuses a board that does not configure its report.
    sed -i.bak 's/"keyboard", //' weird.toml
    if "$cli" build > ../keyboard-refusal.log 2>&1; then
        echo 'ERROR: Keyboard.h built without a keyboard report' >&2
        exit 1
    fi
    grep -q 'Keyboard.h needs hid' ../keyboard-refusal.log
)
# QFN28: a composite gamepad on the custom-board scaffold.
"$cli" init "$work/qfn usb" --custom --chip ch32x035g8u6 --runtime arduino
(
    cd "$work/qfn usb"
    printf '\n[env.prototype.board_overrides.usb]\nhid = ["gamepad"]\n' >> weird.toml
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <weird/UsbHid.h>

static weird::Gamepad pad;

void setup() { pad.begin(); }

void loop() {
    pad.press(1);
    pad.send();
    delay(500);
}
SKETCH
    "$cli" sync
    "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
)
# ---- PIOC -------------------------------------------------------------------
# Assembler, simulator, pioc!, the #[program] compiler and the ready-made
# programs on the host, then the driver for both parts, [pioc] boards, the
# examples, the self-test and the Rust-program probe.
cargo test --locked -p weird-pioc --features std
cargo test --locked -p weird-pioc-compiler
cargo test --locked -p weird-pioc-macros
cargo test --locked -p weird-pioc-programs
cargo test --locked -p weird-hal-wch --features pioc
cargo test --locked -p weird-board-config pioc
cargo clippy --locked -p weird-pioc -p weird-pioc-compiler -p weird-pioc-macros -p weird-pioc-programs --all-targets --features weird-pioc/std -- -D warnings
cargo clippy --locked -p weird-pioc -p weird-pioc-programs --target "$ch32_target" -- -D warnings
for chip in ch32x035g8u6 ch32x035c8t6; do
    cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$chip,pioc" -- -D warnings
    cargo clippy --locked -p weird-hal --target "$ch32_target" --no-default-features --features "$chip,usb,embassy-time-driver,pioc" -- -D warnings
    cargo clippy --locked -p weird-hal-ffi --target "$ch32_target" --features "$chip,analog,irq,storage,pioc" -- -D warnings
done
if cargo build --locked -p weird-hal-ffi --target riscv32imac-unknown-none-elf --features d121bav,pioc 2>/dev/null; then
    echo 'ERROR: the D121 FFI accepted the pioc feature' >&2
    exit 1
fi
# [pioc] on the SWD pads needs the explicit opt-in.
cat > "$work/pioc-swd.toml" <<'BOARD'
extends = "ch32-pico"
id = "pioc-swd"
[pioc]
io0 = "PC18"
BOARD
if "$cli" board check "$work/pioc-swd.toml" > "$work/pioc-swd.log" 2>&1; then
    echo 'ERROR: [pioc] on PC18 was accepted without release_swd' >&2
    exit 1
fi
grep -q 'release_swd = true' "$work/pioc-swd.log"
printf 'release_swd = true\n' >> "$work/pioc-swd.toml"
"$cli" board check "$work/pioc-swd.toml"
# QFN28 Arduino with [pioc]: the PIOC group links only when the sketch calls it.
"$cli" init "$work/qfn pioc" --custom --from "$PWD/examples/ch32x035/boards/splitflap-module.toml" --runtime arduino
(
    cd "$work/qfn pioc"
    printf '\n[pioc]\nio0 = "PC18"\nrelease_swd = true\n' >> boards/custom.toml
    "$cli" board check boards/custom.toml
    "$cli" sync
    "$cli" build > default.log 2>&1 || { cat default.log >&2; exit 1; }
    if grep 'Arduino C ABI groups' default.log | grep -q pioc; then
        echo 'ERROR: a sketch without PIOC calls linked the pioc group' >&2
        exit 1
    fi
    cat > src/main.cpp <<'SKETCH'
#include <Arduino.h>
#include <weird/Pioc.h>

static weird::NeoPixel<8> strip;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    strip.begin();
}

void loop() {
    strip.fill(weird::NeoPixel<8>::Color(0, 0, millis() & 0xff));
    strip.show();
    delay(20);
}
SKETCH
    "$cli" build > pioc.log 2>&1 || { cat pioc.log >&2; exit 1; }
    grep 'Arduino C ABI groups' pioc.log | grep -q pioc
)
(
    cd examples/ch32-pico
    for env in pioc-neopixel pioc-custom pioc-rust; do
        WEIRDO_SDK="$OLDPWD" "$cli" --env "$env" build
        test -s "target/weirdo/$env/riscv32imc-unknown-none-elf/release/$env"
    done
)
(
    cd docs/internal/development/runtime-probes/ch32-pioc-selftest
    "$cli" sync
    # The image check refuses RAM above 0x2000_4000 for a [pioc] board.
    WEIRDO_SDK="$OLDPWD" "$cli" build
    test -s target/weirdo/prototype/riscv32imc-unknown-none-elf/release/arduino.bin
)
(
    cd docs/internal/development/runtime-probes/ch32-pioc-rust
    WEIRDO_SDK="$OLDPWD" "$cli" build
    test -s target/weirdo/rust/riscv32imc-unknown-none-elf/release/pioc-rust
)
# --- Provisioning: welcome firmware and weirdo provision/erase refusals -----
# Build-only: every command below must refuse before any USB enumeration.
(
    cd factory/ch32-pico
    WEIRDO_SDK="$OLDPWD" "$cli" build > "$work/welcome.log" 2>&1 || { cat "$work/welcome.log" >&2; exit 1; }
    grep 'flash bytes' "$work/welcome.log"
    test -s target/weirdo/welcome/riscv32imc-unknown-none-elf/release/welcome
)
(
    cd examples/ch32-pico
    WEIRDO_SDK="$OLDPWD" "$cli" --env board-io build > /dev/null 2>&1
)
welcome_dir="$PWD/factory/ch32-pico/target/weirdo"
board_io_dir="$PWD/examples/ch32-pico/target/weirdo"
cat > "$work/no-usb.toml" <<'BOARD'
schema = 1
id = "no-usb"
chip = "ch32x035c8t6"
recovery = "swd"

[upload]
reset = "manual-isp"

[console]
peripheral = "usart2"
tx = "PA2"
rx = "PA3"
baud = 115200
BOARD
mkdir "$work/station"
refuse() {
    expected=$1
    shift
    if (cd "$work/station" && WEIRDO_SDK="$OLDPWD" "$cli" "$@") > "$work/refusal.log" 2>&1; then
        echo "ERROR: weirdo $* was accepted" >&2
        exit 1
    fi
    if ! grep -q "$expected" "$work/refusal.log"; then
        echo "ERROR: weirdo $* refused without '$expected':" >&2
        cat "$work/refusal.log" >&2
        exit 1
    fi
}
refuse 'not --env, --port or --device' provision --port /dev/null
refuse 'not --env, --port or --device' --device a1b2c3d400000004 provision
refuse 'supports CH32 boards' --board guition-jc4827q343 provision
refuse 'USB CDC console' --board "$work/no-usb.toml" provision
refuse 'not an image for the welcome environment' provision --image "$board_io_dir/board-io/riscv32imc-unknown-none-elf/release/board-io"
refuse 'requires a checked ELF' provision --image "$welcome_dir/welcome/riscv32imc-unknown-none-elf/release/welcome.bin"
refuse 'unexpected argument' provision --write-option-bytes
refuse 'no factory firmware factory/no-such-board' provision --factory no-such-board
refuse 'not a path' provision --factory ../examples/ch32-pico
refuse 'No device was opened' erase
refuse 'supports CH32 boards' --board guition-jc4827q343 erase --yes
# --- end provisioning --------------------------------------------------------
