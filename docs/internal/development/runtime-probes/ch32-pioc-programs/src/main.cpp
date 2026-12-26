#include <Arduino.h>
#include "encoder.pioc.h"
#include "hx711.pioc.h"
#include "uart.pioc.h"
#include "dht22.pioc.h"
#include "dshot.pioc.h"
#include "leds.pioc.h"
#include "wave.pioc.h"
#include "wake.pioc.h"
#include "onewire.pioc.h"
#include "latch.pioc.h"

weird::Pioc pioc;
#define REG(a) (*(volatile uint32_t *)(0x40011000 + a))
#define INDR REG(0x08)
#define CFGXR REG(0x1c)
#define BSXR REG(0x20)
static uint32_t saved, perMs;
static inline uint32_t ticks() { return *(volatile uint32_t *)0xe000f008; }
#define IO0_BIT (1u << 18)
#define IO1_BIT (1u << 19)
static void drive(bool io0, bool io1) {
    saved = CFGXR;
    uint32_t c = saved;
    if (io0) c = (c & ~0xf00u) | 0x300;
    if (io1) c = (c & ~0xf000u) | 0x3000;
    CFGXR = c;
}
static void release() { CFGXR = saved; }
static inline void put(int pin, bool high) { BSXR = 1u << (pin + (high ? 2 : 18)); }
static void us(uint32_t n) { delayMicroseconds(n); }

static void encoder_() {
    pioc.run(encoder::code); us(300);
    Serial.print("idle 3: "); Serial.print((INDR >> 18) & 3); Serial.print(" position "); Serial.println(pioc.call(encoder::position()));
    // Known levels before it starts to count.
    put(0, 0); put(1, 0); drive(true, true); us(50);
    pioc.call(encoder::set_position(0));
    int at = 0;
    static const uint8_t cycle[4] = {0, 1, 3, 2};
    auto turn = [&](int steps, uint32_t wait) {
        for (int i = 0; i < abs(steps); i++) {
            at += steps > 0 ? 1 : -1;
            uint8_t p = cycle[at & 3];
            put(0, p & 1); put(1, p & 2); if (wait) us(wait);
        }
        us(20);
    };
    turn(12, 20); Serial.print("12: "); Serial.println(int16_t(pioc.call(encoder::position())));
    turn(-20, 5); Serial.print("-8: "); Serial.println(int16_t(pioc.call(encoder::position())));
    turn(30000, 2); Serial.print("29992: "); Serial.println(int16_t(pioc.call(encoder::position())));
    Serial.print("missed 0: "); Serial.println(pioc.get(encoder::MISSED));
    release();
}

__attribute__((noinline, section(".data.scale"))) static bool scale(int32_t value) {
    uint32_t words[25];
    for (int i = 0; i < 24; i++) words[i] = (value >> (23 - i)) & 1 ? 1u << 3 : 1u << 19;
    words[24] = 1u << 3;
    bool all = true;
    noInterrupts();
    put(1, 0);
    for (int i = 0; i < 25; i++) {
        uint32_t w = words[i];
        int n = 20000;
        while (!(INDR & IO0_BIT)) if (!--n) { all = false; goto out; }
        BSXR = w;
        while (INDR & IO0_BIT) {}
    }
out:
    put(1, 1);
    interrupts();
    return all;
}
static void hx711_() {
    pioc.run(hx711::code); us(200);
    Serial.print("idle high: "); Serial.print((INDR >> 19) & 1); Serial.print(" values "); Serial.println(pioc.available(hx711::VALUES));
    put(1, 1); drive(false, true);
    static const int32_t values[] = {-1234, 8388607, -8388608, 1, 0x5a5a5a};
    for (int32_t value : values) {
        bool clocked = scale(value);
        delay(1);
        uint8_t b[3] = {};
        size_t n = pioc.available(hx711::VALUES);
        for (auto &x : b) pioc.pop(hx711::VALUES, x);
        int32_t got = b[0] | int32_t(b[1]) << 8 | int8_t(b[2]) * 65536;
        Serial.print(value); Serial.print(": "); Serial.print(got); Serial.print(" bytes ");
        Serial.print(n); Serial.println(clocked ? "" : " (no clock)");
    }
    release();
}

static void uart_() {
    pioc.run(uart::code); us(300);
    Serial.print("idle high: "); Serial.print((INDR >> 19) & 1); Serial.print(" lost "); Serial.println(pioc.get(uart::LOST));
    put(1, 1); drive(false, true);
    us(100);
    // The recorder has time to start.
    const char *in = "Hi there, PIOC!";
    String got;
    uint8_t byte;
    for (const char *c = in; *c; c++) {
        noInterrupts();
        uint32_t start = ticks();
        uint16_t frame = 0x200 | uint8_t(*c) << 1;
        for (int i = 0; i < 10; i++) {
            put(1, frame >> i & 1);
            while (ticks() - start < (i + 1) * perMs * 10 / 1152) {}
        }
        interrupts();
        pioc.push(uart::TX, *c);
        while (pioc.pop(uart::RX, byte)) got += char(byte);
    }
    delay(2);
    while (pioc.pop(uart::RX, byte)) got += char(byte);
    Serial.print(perMs); Serial.print(" uart: "); Serial.println(got);
    Serial.print("lost 0: "); Serial.println(pioc.get(uart::LOST));
    release();
}
static void hello() {
    pioc.run(uart::code);
    delay(20);
    for (;;) {
        for (const char *c = "Hello from the PIOC\r\n"; *c;) if (pioc.push(uart::TX, *c)) c++;
        delay(3);
        if (Serial.available()) return;
    }
}

static void dht_(uint16_t humidity, uint16_t temperature, bool broken) {
    pioc.run(dht22::code);
    us(100);
    uint8_t bytes[5] = {uint8_t(humidity >> 8), uint8_t(humidity), uint8_t(temperature >> 8), uint8_t(temperature)};
    bytes[4] = bytes[0] + bytes[1] + bytes[2] + bytes[3] + broken;
    noInterrupts();
    pioc.send(dht22::measure().number);
    us(500);
    bool low = !(INDR & IO0_BIT);
    us(400);
    // This also stands in for the resistor.
    put(0, 1); drive(true, false);
    us(140);
    put(0, 0);
    us(80); put(0, 1); us(80);
    for (int i = 0; i < 40; i++) {
        put(0, 0); us(50); put(0, 1); us(bytes[i / 8] >> (7 - i % 8) & 1 ? 70 : 26);
    }
    put(0, 0); us(50); put(0, 1);
    release();
    interrupts();
    delay(1);
    auto r = pioc.receive();
    Serial.print("low "); Serial.print(low); Serial.print(" reply "); Serial.print(r.status); Serial.print(" "); Serial.print(r.value);
    Serial.print(" humidity "); Serial.print(pioc.get(dht22::HUMIDITY));
    Serial.print(" temperature "); Serial.println(pioc.get(dht22::TEMPERATURE));
}

static void show(const char *what) {
    uint8_t r[30]; pioc.readData(0, r, 30);
    Serial.print(what); for (auto x : r) { Serial.print(" "); Serial.print(x, HEX); } Serial.println();
}
static void wakes() {
    pioc.run(wake::code); put(0, 0); drive(true, false); us(100); show("start: wakes, port, sleeps");
    for (int i = 0; i < 4; i++) { put(0, !(i & 1)); us(100); show(i & 1 ? "low" : "high"); }
    release();
}
// A 1-Wire sensor. Its pull-up is a short pulse, because the pin holds its level.
#define DIR0_OUT (*(volatile uint8_t *)(0x40026c0a) & 1)
static uint32_t wired, floats;
static inline void pulse() { BSXR = 1u << 2; CFGXR = wired; CFGXR = floats; }
__attribute__((noinline, section(".data.sensor"))) static void sensor(uint8_t *got, const uint8_t *answer, bool present, uint32_t clocks) {
    uint32_t begin = ticks();
    int bit = 0;
    while (ticks() - begin < clocks) {
        if (!DIR0_OUT) { if (!(INDR & IO0_BIT)) pulse(); continue; }
        // The program has the line. See whether it pulls it low.
        if (INDR & IO0_BIT) { if (DIR0_OUT && (INDR & IO0_BIT)) got[15]++; continue; }
        uint32_t fell = ticks();
        if (answer && !(answer[bit / 8] >> (bit % 8) & 1)) {
            // Send a zero: hold the line for 30 us.
            BSXR = 1u << 18; CFGXR = wired;
            while (ticks() - fell < 30 * 6) {}
            CFGXR = floats; bit++;
            continue;
        }
        while (DIR0_OUT && ticks() - fell < 600 * 6) {}
        uint32_t low = ticks() - fell;
        pulse();
        if (low > 400 * 6) {
            got[14]++;
            if (present) {
                while (ticks() - fell < low + 30 * 6) {}
                BSXR = 1u << 18; CFGXR = wired;
                while (ticks() - fell < low + 130 * 6) {}
                pulse();
            }
        } else {
            if (low < 15 * 6) got[bit / 8] |= 1 << (bit % 8);
            bit++;
        }
    }
    got[13] = bit;
}
template <size_t N> static void wires(const char *name, const uint16_t (&code)[N]) {
    Serial.println(name);
    pioc.run(code);
    saved = CFGXR; floats = saved; wired = (saved & ~0xf00u) | 0x300;
    uint8_t got[16];
    auto step = [&](const char *what, uint8_t command, const uint8_t *data, int n, const uint8_t *answer, bool present, uint32_t time) {
        memset(got, 0, 16);
        if (n) pioc.writeData(0, data, n);
        noInterrupts();
        pulse();
        pioc.send(command);
        sensor(got, answer, present, time * 6);
        interrupts();
        delay(1);
        auto r = pioc.receive();
        uint8_t regs[5]; pioc.readData(0, regs, 5);
        Serial.print(what); Serial.print(": status "); Serial.print(r.status); Serial.print(" reply "); Serial.print(r.value);
        Serial.print(" resets "); Serial.print(got[14]); Serial.print(" bits "); Serial.print(got[13]); Serial.print(" drove high "); Serial.print(got[15]); Serial.print(" got");
        for (int i = 0; i < 3; i++) { Serial.print(" "); Serial.print(got[i], HEX); }
        Serial.print(" registers"); for (int i = 0; i < 5; i++) { Serial.print(" "); Serial.print(regs[i], HEX); }
        Serial.println();
    };
    step("reset with a sensor", 1, nullptr, 0, nullptr, true, 1500);
    step("reset without one", 1, nullptr, 0, nullptr, false, 1500);
    const uint8_t two[] = {2, 0xcc, 0x44};
    step("write cc 44", 2, two, 3, nullptr, false, 1800);
    const uint8_t four[] = {4}, answer[] = {0x91, 0x01, 0x4b, 0x7f, 0xff, 0xff};
    step("read 91 01 4b 7f", 3, four, 1, answer, false, 3500);
    CFGXR = saved;
}
static void latches() {
    pioc.run(latch::code); put(0, 0); put(1, 0); drive(true, true);
    static const char *const tests[] = {"nothing", "write DIR", "BC OUT1", "BC OUT0", "BC DIR1", "BC DIR0"};
    for (auto name : tests) {
        us(200);
        put(0, 1); put(1, 1); us(5); pioc.set(latch::STEP, 1); us(200);
        put(0, 0); put(1, 0); us(5); pioc.set(latch::STEP, 2); us(200);
        Serial.print(name);
        Serial.print(": low "); Serial.print(pioc.get(latch::A), HEX);
        Serial.print(" high "); Serial.print(pioc.get(latch::B), HEX);
        Serial.print(" low "); Serial.println(pioc.get(latch::C), HEX);
        pioc.set(latch::STEP, 3);
    }
    release();
}

void setup() {
    Serial.begin(115200);
    uint32_t t = ticks(); delay(100); perMs = (ticks() - t) / 100;
    Serial.print("begin "); Serial.println(pioc.begin());
}
void loop() {
    if (!Serial.available()) return;
    switch (Serial.read()) {
    case 'e': encoder_(); break;
    case 'p': wakes(); break;
    case '1': wires("1-Wire", onewire::code); break;
    case 'o': latches(); break;
    case 'h': hx711_(); break;
    case 'u': uart_(); break;
    case 't': hello(); break;
    case 'd': dht_(400, 215, false); dht_(987, 0x8000 | 101, false); dht_(400, 215, true); break;
    case 'n': pioc.run(dht22::code); us(50); Serial.print("no sensor 0: "); Serial.println(pioc.call(dht22::measure())); break;
    case 's': pioc.run(dshot::code); break;
    case 'S': Serial.print("throttle "); Serial.println(pioc.call(dshot::throttle(1046))); break;
    case 'l': pioc.run(leds::code); pioc.set(leds::STEP_MS, 1); break;
    case 'L': Serial.print("color "); Serial.println(pioc.call(leds::color(255, 80, 0))); break;
    case 'w': pioc.run(wave::code); pioc.set(wave::HALF_US, 100); break;
    }
    Serial.println("ok");
}
