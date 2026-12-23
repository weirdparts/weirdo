#include <Arduino.h>
#include <weird/Comparator.h>
#include <weird/OpAmp.h>
#include <weird/TouchKey.h>

// ch32-pico analog front end checks. 't' needs no wiring: comparator and
// open-loop op-amp inputs are driven as GPIO outputs (the pad is the analog
// input), outputs are read from INDR or the ADC, and the PGA amplifies the
// board's VBUS / 11 divider on PB0. 'k' asks the user to touch header pin 31
// (PA0) and streams counts meanwhile. 'r' calibrates PA0, sweeps the charge
// time two ways (through the driver, and in WCH's order with touch mode held
// on), sweeps the discharge time, then streams for 10 s: touch pin 31 during
// the stream. Check lines are "<id> ok|FAIL <value>"; info lines are
// "<id> info <values...>"; then PASSED/FAILED <n>.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))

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
static uint32_t base(pin_size_t pad) {
    return pad < 32 ? 0x40010800 : 0x40010C00;
}
static bool level(pin_size_t pad) {
    return (REG(base(pad) + 0x08) >> (pad % 32)) & 1;
}
static void setCfg(pin_size_t pad, uint32_t value) {
    static const uint32_t offset[] = {0x00, 0x04, 0x1c}; // CFGLR, CFGHR, CFGXR
    volatile uint32_t &cfg = REG(base(pad) + offset[(pad % 32) / 8]);
    unsigned shift = (pad % 8) * 4;
    cfg = (cfg & ~(0xfu << shift)) | value << shift;
}
static const uint32_t ANALOG = 0b0000, OUTPUT_PP = 0b0011, INPUT_FLOATING = 0b0100;
// Drive a pad claimed by an analog unit as a GPIO output.
static void drive(pin_size_t pad, bool high) {
    volatile uint32_t &out = REG(base(pad) + 0x0C);
    if (high)
        out |= 1u << (pad % 32);
    else
        out &= ~(1u << (pad % 32));
    setCfg(pad, OUTPUT_PP);
}

static volatile unsigned edges;
static void onEdge() { edges++; }

struct Route {
    uint8_t unit, positive, negative, output;
};
// PC19 (CMP1 P0) is SWD and PC3 (every N1/N0 alternative) is not bonded on LQFP48.
static const Route comparators[] = {
    {1, 0, 23, 1}, {2, 12, 22, 34}, {2, 11, 22, 34}, {3, 13, 2, 35}, {3, 14, 2, 35},
};

static void testComparators() {
    unsigned id = 300;
    for (const Route &r : comparators) {
        weird::Comparator c;
        uint32_t status = c.begin(r.unit, r.positive, r.negative, id == 300);
        drive(r.positive, true);
        drive(r.negative, false);
        delay(1);
        bool high = c.read().value == 1 && level(r.output);
        drive(r.positive, false);
        drive(r.negative, true);
        delay(1);
        bool low = c.read().value == 0 && !level(r.output);
        edges = 0;
        uint32_t attached = c.attach(onEdge, weird::Comparator::Change);
        for (unsigned i = 0; i < 10; i++) {
            drive(r.positive, true);
            drive(r.negative, false);
            delay(1);
            drive(r.positive, false);
            drive(r.negative, true);
            delay(1);
        }
        unsigned seen = edges;
        c.detach();
        setCfg(r.positive, ANALOG);
        setCfg(r.negative, ANALOG);
        long value = r.unit * 1000000L + r.positive * 1000 + r.negative;
        check(id, status == WEIRD_OK && high && low, value);
        if (!(status == WEIRD_OK && high && low))
            info(id, status * 100 + high * 10 + low);
        check(id + 1, attached == WEIRD_OK && seen == 20, attached == WEIRD_OK ? seen : -1);
        check(id + 2, c.end() == WEIRD_OK, 0);
        id += 10;
    }
    weird::Comparator c;
    check(350, c.begin(1, 12, 23) == WEIRD_INVALID_ARGUMENT, 0); // PA12 is CMP2's
    check(351, c.begin(1, 0, 67) == WEIRD_INVALID_ARGUMENT, 0);  // PC3: not on LQFP48
    check(352, c.begin(4, 0, 23) == WEIRD_NOT_SUPPORTED, 0);
    check(353, c.begin(1, 0, 23) == WEIRD_OK, 0);
    weird::Comparator same;
    check(354, same.begin(1, 0, 23) == WEIRD_BUSY, 0);
    c.end();
}

// The core keeps a handle for every pin analogRead or pinMode touches, so
// pads the analog units claim later are read through their own handle.
static unsigned adcAverage(pin_size_t pad) {
    auto adc = weird_adc_open(pad);
    if (adc.status != WEIRD_OK)
        return 0;
    unsigned long sum = 0;
    for (unsigned i = 0; i < 16; i++)
        sum += weird_adc_read(adc.value).value;
    weird_close(adc.value);
    return sum / 16;
}

static unsigned average(weird::OpAmp &amp) {
    unsigned long sum = 0;
    for (unsigned i = 0; i < 16; i++)
        sum += amp.read().value;
    return sum / 16;
}

static void testOpAmps() {
    // OPA2 open loop: PA7 +, PA5 -, then OUT0 PA4 (ADC 4) or OUT1 PA2 (ADC 2).
    const uint8_t outputs[] = {4, 2};
    unsigned id = 400;
    for (uint8_t out : outputs) {
        weird::OpAmp amp;
        uint32_t status = amp.begin(2, 7, 5, out);
        drive(7, true);
        drive(5, false);
        delay(1);
        unsigned high = average(amp);
        drive(7, false);
        drive(5, true);
        delay(1);
        unsigned low = average(amp);
        setCfg(7, ANALOG);
        setCfg(5, ANALOG);
        check(id, status == WEIRD_OK && high > 3500 && low < 600, high * 10000L + low);
        amp.end();
        id++;
    }
    // PA1 as N2, the inverting input without feedback (NSEL=2, FB off).
    {
        weird::OpAmp amp;
        uint32_t status = amp.begin(2, 7, 1, 4);
        drive(7, true);
        drive(1, false);
        delay(1);
        unsigned high = average(amp);
        drive(7, false);
        drive(1, true);
        delay(1);
        unsigned low = average(amp);
        setCfg(7, ANALOG);
        setCfg(1, ANALOG);
        check(402, status == WEIRD_OK && high > 3500 && low < 600, high * 10000L + low);
        amp.end();
    }
    id = 403;
    // OPA2 PGA x4 on P0 (PA7) and on P1 (PB3, the LED pad): rails only.
    const uint8_t positives[] = {7, 35};
    for (uint8_t p : positives) {
        weird::OpAmp amp;
        uint32_t status = amp.begin(2, p, WEIRD_NO_PIN, 4, 4);
        drive(p, false);
        delay(1);
        unsigned low = average(amp);
        drive(p, true);
        delay(1);
        unsigned high = average(amp);
        setCfg(p, ANALOG);
        check(id, status == WEIRD_OK && high > 3500 && low < 300, high * 10000L + low);
        amp.end();
        id++;
    }
    // OPA1 PGA on PB0 = VBUS / 11 (about 0.48 V), output OUT0 PA3 (ADC 3).
    // Measure the input first while PB0 is a plain ADC pad.
    unsigned vbus = adcAverage(WEIRD_PIN_VBUS_SENSE);
    info(410, vbus);
    const uint8_t gains[] = {4, 8, 16, 32};
    unsigned measured[4] = {};
    for (unsigned n = 0; n < 4; n++) {
        weird::OpAmp amp;
        uint32_t status = amp.begin(1, 32, WEIRD_NO_PIN, 3, gains[n]);
        delay(1);
        measured[n] = status == WEIRD_OK ? average(amp) : 0;
        info(411 + n, status * 10000L + measured[n]);
        amp.end();
    }
    // x4 stays below VDD for VBUS up to about 9 V; allow +-12% (offset and
    // ladder tolerance). The larger gains saturate near VDD on a 5 V supply.
    unsigned long expected = 4UL * vbus;
    check(415, vbus > 450 && measured[0] * 100UL > expected * 88 && measured[0] * 100UL < expected * 112,
          measured[0]);
    check(416, measured[1] > measured[0] && measured[3] > 3500, measured[1] * 10000L + measured[3]);
    // x16 with the ladder returned to PA1: PA1 low behaves like ground,
    // PA1 high drives the output to the low rail.
    {
        weird::OpAmp amp;
        uint32_t status = amp.begin(1, 32, 1, 3, 16);
        drive(1, false);
        delay(1);
        unsigned grounded = average(amp);
        drive(1, true);
        delay(1);
        unsigned raised = average(amp);
        setCfg(1, ANALOG);
        check(417, status == WEIRD_OK && grounded > 3500 && raised < 600, grounded * 10000L + raised);
        // PA1 is claimed: CMP1 cannot take its output pad.
        weird::Comparator c;
        check(418, c.begin(1, 0, 23) == WEIRD_BUSY, 0);
        amp.end();
    }
    // OPA1 OUT1 is PB5, which has no ADC channel: read its digital level.
    {
        weird::OpAmp amp;
        uint32_t status = amp.begin(1, 32, WEIRD_NO_PIN, 37, 8);
        check(419, status == WEIRD_OK && amp.read().status == WEIRD_NOT_SUPPORTED, status);
        setCfg(37, INPUT_FLOATING);
        delay(1);
        bool saturated = level(37);
        setCfg(37, ANALOG);
        amp.end();
        weird::OpAmp low;
        low.begin(1, 32, 1, 37, 16);
        drive(1, true);
        setCfg(37, INPUT_FLOATING);
        delay(1);
        bool pulled = level(37);
        setCfg(37, ANALOG);
        setCfg(1, ANALOG);
        low.end();
        check(420, saturated && !pulled, saturated * 10 + pulled);
    }
    weird::OpAmp amp, busy;
    check(430, amp.begin(1, 7, 6, 3) == WEIRD_INVALID_ARGUMENT, 0); // PA7 is OPA2's
    check(431, amp.begin(3, 7, 5, 4) == WEIRD_NOT_SUPPORTED, 0);
    check(432, amp.begin(2, 7, WEIRD_NO_PIN, 4, 5) == WEIRD_INVALID_ARGUMENT, 0);
    check(433, amp.begin(2, 7, 5, 4, 4) == WEIRD_INVALID_ARGUMENT, 0);
    check(434, amp.begin(2, 7, 5, 4) == WEIRD_OK, 0);
    check(435, busy.begin(2, 35, 33, 2) == WEIRD_BUSY, 0);
    amp.end();
}

static bool calibrated(weird::TouchKey &key, unsigned id);

static void testTouchIdle() {
    // Untouched header pads: a measurement completes and lies in range.
    const pin_size_t pads[] = {0, 2, 4, 5, 7};
    unsigned id = 500;
    for (pin_size_t pad : pads) {
        weird::TouchKey key;
        uint32_t status = key.begin(pad);
        auto raw = key.read();
        check(id, status == WEIRD_OK && raw.status == WEIRD_OK && raw.value > 0 && raw.value <= 4095,
              raw.value);
        calibrated(key, id + 20); // status, charge, untouched reading
        id++;
    }
    // touchRead keeps its pad in the core's table; PA6 is not used above.
    uint32_t raw = touchRead(6);
    check(505, weirdLastError() == WEIRD_OK && raw > 0 && raw <= 4095, raw);
    touchRead(8); // PA8 has no ADC channel
    check(510, weirdLastError() == WEIRD_NOT_SUPPORTED, weirdLastError());
    // Touch mode is per conversion: ordinary reads still work afterwards.
    touchRead(6);
    unsigned vbus = adcAverage(WEIRD_PIN_VBUS_SENSE);
    check(511, vbus > 450 && vbus < 750, vbus);
}

static const uint16_t charges[] = {1,   2,   3,   4,   6,   8,   11,  16,  23,  32,
                                   45,  64,  91,  128, 181, 256, 362, 512, 724, 1024};
struct Stats {
    unsigned mean, spread;
};
static Stats stats(weird::TouchKey &key, unsigned samples) {
    unsigned lo = 4095, hi = 0;
    unsigned long sum = 0;
    for (unsigned i = 0; i < samples; i++) {
        unsigned raw = key.read().value;
        lo = raw < lo ? raw : lo;
        hi = raw > hi ? raw : hi;
        sum += raw;
    }
    return {unsigned(sum / samples), hi - lo};
}
static void line(unsigned id, long a, long b, long c = -1) {
    Serial.print(id);
    Serial.print(" info ");
    Serial.print(a);
    Serial.print(' ');
    Serial.print(b);
    if (c >= 0) {
        Serial.print(' ');
        Serial.print(c);
    }
    Serial.println();
}
// Calibrate and report: charge, untouched reading. Returns true when in range.
static bool calibrated(weird::TouchKey &key, unsigned id) {
    auto c = key.calibrate();
    line(id, c.status, c.value & 0xffff, c.value >> 16);
    return c.status == WEIRD_OK;
}

static void testTouchUser() {
    weird::TouchKey key;
    Serial.println("touch: keep header pin 31 (PA0) untouched");
    delay(1500);
    check(600, key.begin(0) == WEIRD_OK, 0);
    check(601, calibrated(key, 602), 0); // 602: status, charge, reading
    Stats idle = stats(key, 100);
    unsigned threshold = idle.spread * 4 > 20 ? idle.spread * 4 : 20;
    line(603, idle.mean, idle.spread, threshold);
    key.configure(threshold, 3);
    key.touched(); // seeds the baseline untouched
    Serial.println("touch: TOUCH and hold header pin 31 (PA0) now");
    // 610: raw, touched, every 100 ms for 10 s or until 1 s after the press.
    bool pressed = false;
    unsigned long heldSum = 0, start = millis(), pressedAt = 0;
    unsigned held = 0;
    while (millis() - start < 10000 && !(pressed && millis() - pressedAt > 1000)) {
        bool now = key.touched().value;
        unsigned raw = key.read().value;
        if (now && !pressed)
            pressedAt = millis();
        pressed |= now;
        if (now) {
            heldSum += raw;
            held++;
        }
        line(610, raw, now);
        delay(100);
    }
    long heldMean = held ? heldSum / held : 0;
    line(604, heldMean, heldMean - long(idle.mean));
    check(606, pressed, pressed);
    Serial.println("touch: RELEASE header pin 31 (PA0)");
    bool released = false;
    start = millis();
    while (pressed && millis() - start < 10000 && !released) {
        released = !key.touched().value;
        line(611, key.read().value, !released);
        delay(100);
    }
    check(607, released, released);
    key.end();
}

// WCH's EVT order: touch mode enabled once, then charge time to IDATAR1 and
// discharge time to RDATAR per conversion. Channel 0 (PA0), 11-cycle sample.
static unsigned wchTouch(uint16_t charge, uint16_t discharge) {
    const uint32_t adc = 0x40012400;
    REG(adc + 0x10) = (REG(adc + 0x10) & ~7u) | 7; // SAMPTR2 SMP0 = 11 cycles
    REG(adc + 0x34) &= ~0x1fu;                       // RSQR3 SQ1 = channel 0
    REG(adc + 0x3c) = charge;
    REG(adc + 0x4c) = discharge;
    unsigned long start = micros();
    while (!(REG(adc) & 2)) // STATR EOC
        if (micros() - start > 10000)
            return 0xffff;
    return REG(adc + 0x4c) & 0xffff;
}

static void streamTouch() {
    weird::TouchKey key;
    Serial.println("touch: keep header pin 31 (PA0) untouched until the stream");
    delay(1500);
    line(700, key.begin(0), 0);
    calibrated(key, 701); // status, charge, reading
    // 710: charge, mean, spread through the driver (touch mode per conversion).
    for (uint16_t charge : charges) {
        key.setTiming(charge, 8);
        Stats s = stats(key, 16);
        line(710, charge, s.mean, s.spread);
    }
    // 720: the same in WCH's order with touch mode held on.
    REG(0x40012404) |= 1u << 24; // CTLR1 TKENABLE
    for (uint16_t charge : charges) {
        unsigned lo = 0xffff, hi = 0;
        unsigned long sum = 0;
        for (unsigned i = 0; i < 16; i++) {
            unsigned raw = wchTouch(charge, 8);
            lo = raw < lo ? raw : lo;
            hi = raw > hi ? raw : hi;
            sum += raw;
        }
        line(720, charge, sum / 16, hi - lo);
    }
    REG(0x40012404) &= ~(1u << 24);
    // 730: discharge, mean, spread at the calibrated charge.
    auto c = key.calibrate();
    line(701, c.status, c.value & 0xffff, c.value >> 16);
    uint16_t charge = c.status == WEIRD_OK ? c.value & 0xffff : 128;
    const uint16_t discharges[] = {1, 8, 32, 128, 512};
    for (uint16_t d : discharges) {
        key.setTiming(charge, d);
        Stats s = stats(key, 16);
        line(730, d, s.mean, s.spread);
    }
    key.calibrate();
    key.configure(40, 3);
    key.touched();
    Serial.println("touch: stream for 10 s; touch and release header pin 31 (PA0)");
    // 740: raw, touched, every 100 ms.
    unsigned long start = millis();
    while (millis() - start < 10000) {
        bool now = key.touched().value;
        line(740, key.read().value, now);
        delay(100);
    }
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0)
        return;
    int command = Serial.read();
    if (command == 'r') {
        streamTouch();
        return;
    }
    if (command != 't' && command != 'k')
        return;
    failures = 0;
    analogReadResolution(12);
    if (command == 't') {
        testComparators();
        testOpAmps();
        testTouchIdle();
    } else {
        testTouchUser();
    }
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
