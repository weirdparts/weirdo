#include <Arduino.h>
#include <weird/Pioc.h>
#include "probe.h"
#include "ws2812.h"

// ch32-pico PIOC self-checks that need no wiring. The PIOC drives IO0 on
// PC7, an unconnected pad while SJ1 is open, and the host reads the pad
// back from GPIOC INDR. Expected timings come from the simulator
// (crates/weird-pioc-programs/tests/probe.rs) at 48 MHz.
// Send 't'; each line is "<id> ok|FAIL|info <value>", then PASSED/FAILED <n>.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))
#define GPIOC_INDR REG(0x40011008)
#define PFIC_IPR1 REG(0xE000E024)   // pending bits for interrupts 32..63
#define STK_CTLR REG(0xE000F000)
#define STK_CNTL REG(0xE000F008)
#define PIOC_REG(offset) (*reinterpret_cast<volatile uint8_t *>(0x40026C00 + (offset)))
static const uint32_t PC7 = 1u << 7;
static const uint32_t PIOC_IRQ = 1u << (47 - 32);

static unsigned failures;
static void check(unsigned id, bool ok, long value) {
    Serial.print(id);
    Serial.print(ok ? " ok " : " FAIL ");
    Serial.println(value);
    failures += !ok;
}
static void info(unsigned id, long value) {
    Serial.print(id);
    Serial.print(" info ");
    Serial.println(value);
}
static bool pc7() {
    return GPIOC_INDR & PC7;
}
static bool near(long value, long want, long tolerance) {
    return value >= want - tolerance && value <= want + tolerance;
}

static weird::Pioc pioc;

// "<id> dump" line: the host-visible PIOC registers, for failed checks.
static void dump(unsigned id) {
    static const uint8_t offsets[] = {0x1c, 0x1d, 0x1e, 0x1f, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b};
    static const char *const names[] = {"sys", "rd", "wr", "exch", "ia", "tcnt", "tctl", "tini", "bcyc", "ia2", "dir", "io"};
    Serial.print(id);
    Serial.print(" dump");
    for (unsigned i = 0; i < sizeof offsets; ++i) {
        Serial.print(' ');
        Serial.print(names[i]);
        Serial.print('=');
        Serial.print(PIOC_REG(offsets[i]), HEX);
    }
    Serial.print(" pc7=");
    Serial.println(pc7());
}
static void checkDump(unsigned id, bool ok, long value) {
    check(id, ok, value);
    if (!ok) dump(id);
}
// Restart the loaded program from address 1 so one failure cannot cascade.
static void restart() {
    pioc.reset();
    pioc.start();
    delayMicroseconds(5);
}

// Send a command; while waiting, count PC7 rising edges and high samples.
struct Watch {
    WeirdResult reply;
    unsigned long micros;
    unsigned rises;
    unsigned percentHigh;
};
static Watch watch(uint8_t command, unsigned long timeoutMs = 2000) {
    Watch w{{WEIRD_TIMEOUT, 0}, 0, 0, 0};
    while (pioc.receive().status == WEIRD_OK) {}
    unsigned long start = micros();
    if (pioc.send(command) != WEIRD_OK) {
        w.reply.status = WEIRD_BUSY;
        return w;
    }
    unsigned long high = 0, total = 0;
    bool last = pc7();
    while (micros() - start < timeoutMs * 1000) {
        bool now = pc7();
        w.rises += now && !last;
        high += now;
        total++;
        last = now;
        auto r = pioc.receive();
        if (r.status != WEIRD_WOULD_BLOCK) {
            w.reply = r;
            break;
        }
    }
    w.micros = micros() - start;
    w.percentHigh = total ? high * 100 / total : 0;
    return w;
}
static unsigned risesFor(unsigned long ms) {
    unsigned rises = 0;
    bool last = pc7();
    unsigned long start = micros();
    while (micros() - start < ms * 1000) {
        bool now = pc7();
        rises += now && !last;
        last = now;
    }
    return rises;
}
static unsigned highPercentFor(unsigned long ms) {
    unsigned long high = 0, total = 0, start = micros();
    while (micros() - start < ms * 1000) {
        high += pc7();
        total++;
    }
    return high * 100 / total;
}

static void testProbeProgram() {
    // 1: PC7 belongs to the PIOC, not to GPIO.
    check(1, weird_gpio_open(71, WEIRD_INPUT, 0).status != WEIRD_OK, 71);
    // 2-3: claim the PIOC ([pioc] reserved its SRAM); load and verify.
    check(2, pioc.begin() == WEIRD_OK, 0);
    check(3, pioc.load(PROBE) == WEIRD_OK, sizeof PROBE / 2);
    check(4, pioc.start() == WEIRD_OK, 0);
    // 5: mailbox echo, 256 round trips; the first failure is reported. Echo
    // bytes stay in 0x20..0xFF: 0x01..0x0A are the program's commands (6 with
    // REG0 = 0 runs for 6.5 s), which the first two runs sent by wrapping.
    unsigned bad = 0;
    long first = -1;
    unsigned long start = micros();
    for (unsigned i = 0; i < 256; ++i) {
        uint8_t command = 0x20 + i % 0xe0;
        auto r = pioc.transact(command, 100);
        bool wrong = r.status != WEIRD_OK || r.value != uint8_t(command + 1);
        if (wrong && first < 0) {
            first = i;
            info(5, long(r.status) * 1000 + long(r.value)); // status * 1000 + value
            dump(5);
        }
        bad += wrong;
    }
    check(5, bad == 0, bad);
    info(6, (micros() - start) / 256); // us per round trip
    if (first >= 0) info(6, first);   // index of the first bad round trip
    // 7-9: the PIOC drives PC7; the pad follows; release reads it back.
    restart();
    auto high = pioc.transact(1);
    delayMicroseconds(2);
    bool padHigh = pc7();
    checkDump(7, high.status == WEIRD_OK && high.value == 1 && padHigh, long(high.value) * 10 + padHigh);
    auto low = pioc.transact(2);
    delayMicroseconds(2);
    bool padLow = !pc7();
    checkDump(8, low.status == WEIRD_OK && low.value == 2 && padLow, long(low.value) * 10 + padLow);
    auto released = pioc.transact(3);
    checkDump(9, released.status == WEIRD_OK && released.value <= 1, long(released.status) * 1000 + released.value);
    // 10: shared data registers, both directions.
    restart();
    uint8_t data[16], back[16];
    for (unsigned i = 0; i < 16; ++i) data[i] = i * 17 + 3;
    pioc.writeData(0, data, 16);
    auto inverted = pioc.transact(4);
    pioc.readData(16, back, 16);
    bad = inverted.value != 4;
    for (unsigned i = 0; i < 16; ++i) bad += back[i] != uint8_t(~data[i]);
    checkDump(10, bad == 0, bad);
    // 11: one instruction per clock, two per taken jump: the loop difference
    // between 250 and 50 units is 200 * 771 clocks = 3212.5 us at 48 MHz.
    restart();
    pioc.writeData(0, 250);
    auto slow = watch(5);
    pioc.writeData(0, 50);
    auto fast = watch(5);
    long diff = long(slow.micros) - long(fast.micros);
    checkDump(11, slow.reply.value == 5 && fast.reply.value == 5 && near(diff, 3212, 32), diff);
    // 12-14: square wave: 1024 periods of 4791 clocks (10.019 kHz), 50 % high.
    restart();
    pioc.writeData(0, 4);
    auto square = watch(6);
    checkDump(12, square.reply.value == 6 && near(square.rises, 1024, 3), square.rises);
    check(13, near(square.micros, 102208, 1500), square.micros);
    check(14, near(square.percentHigh, 50, 5), square.percentHigh);
    // 15-17: timer 0 PWM on IO0: 25 % high, 48 MHz / 64 / 256 = 2929.7 Hz.
    restart();
    auto pwm = pioc.transact(8);
    checkDump(15, pwm.status == WEIRD_OK && pwm.value == 8, long(pwm.status) * 1000 + pwm.value);
    unsigned pwmHigh = highPercentFor(50);
    check(16, near(pwmHigh, 25, 3), pwmHigh);
    unsigned pwmRises = risesFor(100);
    check(17, near(pwmRises, 293, 3), pwmRises);
    // 18-20: timer mode: IO0 toggles every 128 * 1024 clocks, 183.1 Hz.
    restart();
    auto timer = pioc.transact(9);
    checkDump(18, timer.status == WEIRD_OK && timer.value == 9, long(timer.status) * 1000 + timer.value);
    unsigned timerRises = risesFor(500);
    check(19, near(timerRises, 92, 2), timerRises);
    auto stop = pioc.transact(10);
    delayMicroseconds(2);
    checkDump(20, stop.value == 10 && !pc7(), long(stop.value) * 10 + pc7());
    // 21-23: SB_INT_REQ reaches the host flag and the PIOC interrupt line.
    restart();
    pioc.send(7);
    delayMicroseconds(10);
    auto status = pioc.status();
    checkDump(21, (status.value & 3) == 1, status.value & 0xff);
    check(22, (PFIC_IPR1 & PIOC_IRQ) != 0, PFIC_IPR1);
    auto after = pioc.transact(0x40);
    delayMicroseconds(5);
    status = pioc.status();
    checkDump(23, after.value == 0x41 && (status.value & 1) == 0, long(after.value) * 1000 + (status.value & 0xff));
    // 24: the PIOC stays responsive after stop/start.
    bool resumed = pioc.stop() == WEIRD_OK && pioc.start() == WEIRD_OK;
    auto echo = pioc.transact(0x50);
    checkDump(24, resumed && echo.value == 0x51, echo.value);
    // 25-26 (info): SYS_CFG after a host read of SFR_CTRL_RD (25) and after a
    // read plus a host write (26). Run 2 read 5 for both: the write leaves the
    // handshake flags alone. The driver still only reads, as WCH's examples.
    restart();
    pioc.send(0x30);
    for (unsigned i = 0; i < 1000 && !(PIOC_REG(0x1c) & 0x40); ++i) delayMicroseconds(1);
    { volatile uint8_t taken = PIOC_REG(0x1d); (void)taken; }
    delayMicroseconds(5);
    info(25, PIOC_REG(0x1c));
    pioc.send(0x31);
    for (unsigned i = 0; i < 1000 && !(PIOC_REG(0x1c) & 0x40); ++i) delayMicroseconds(1);
    { volatile uint8_t taken = PIOC_REG(0x1d); (void)taken; }
    PIOC_REG(0x1d) = 0;
    delayMicroseconds(5);
    info(26, PIOC_REG(0x1c));
    dump(26);
    restart();
}

// The WS2812 program on the raw PIOC: an all-ones frame of 8000 bits; the
// codec period is (last fall - first rise - 42) / 7999 clocks, timed with
// SysTick (read only; at HCLK/8 the result is good to about 0.2 %).
static void testCodec() {
    static uint16_t frame[500];
    for (auto &w : frame) w = 0xffff;
    const uint16_t dataWord = sizeof WS2812 / 2;
    check(30, pioc.load(WS2812) == WEIRD_OK, dataWord);
    check(31, pioc.writeSram(dataWord, frame, 500) == WEIRD_OK, 500);
    pioc.start();
    const uint8_t params[6] = {0xe8, 0x03, 56, uint8_t(dataWord >> 8), uint8_t(dataWord), 0};
    pioc.writeData(0, params, 6);
    // Read SysTick only: it is the Embassy time driver (up-counting, never
    // reloaded), at HCLK/8 unless STCLK (bit 2) selects HCLK.
    uint32_t scale = (STK_CTLR & 0b100) ? 1 : 8;
    bool systick = STK_CTLR & 1;
    noInterrupts();
    pioc.send(1);
    uint32_t first = 0, lastFall = 0;
    bool seen = false, last = false;
    WeirdResult reply{WEIRD_WOULD_BLOCK, 0};
    for (uint32_t spins = 0; spins < 2000000 && reply.status == WEIRD_WOULD_BLOCK; ++spins) {
        bool now = pc7();
        uint32_t t = STK_CNTL;
        if (now && !seen) {
            first = t;
            seen = true;
        }
        if (!now && last) lastFall = t;
        last = now;
        if ((spins & 63) == 0) reply = pioc.receive();
    }
    interrupts();
    check(32, reply.status == WEIRD_OK && reply.value == 0, reply.status);
    if (!systick) {
        info(33, -1);
        return;
    }
    long clocks = long(lastFall - first) * long(scale) - 42;
    long period100 = clocks * 100 / 7999;
    // SB_BIT_CYCLE clocks per bit: 56 (the first hardware run measured 55.99).
    info(33, period100);
    check(34, near(period100, 5600, 30), period100);
}

// The Arduino NeoPixel class (C ABI weird_pioc_neopixel_show).
static void testNeoPixel() {
    pioc.end();
    static weird::NeoPixel<300> strip;
    check(40, strip.begin() == WEIRD_OK, 0);
    strip.fill(weird::NeoPixel<300>::Color(1, 2, 3));
    strip.setBrightness(128);
    unsigned long start = micros();
    check(41, strip.show() == WEIRD_OK, 0);
    // 900 bytes * 8 * 56 clocks + 300 us latch = 8700 us at 48 MHz, plus staging.
    info(42, micros() - start);
    check(43, !pc7(), pc7());
    strip.end();
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0) return;
    if (Serial.read() != 't') return;
    failures = 0;
    testProbeProgram();
    testCodec();
    testNeoPixel();
    pioc.end();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
