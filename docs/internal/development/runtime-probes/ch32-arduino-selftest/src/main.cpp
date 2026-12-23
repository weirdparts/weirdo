#include <Arduino.h>
#ifndef TESTS
#define TESTS 1
#endif
#include <weird/Storage.h>
#include <weird/Uart.h>

// Self-checks that need no wiring. Pad levels are read back from INDR;
// RX edges and EXTI edges come from toggling an input's internal pull.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))
#define GPIOA_INDR REG(0x40010808)
#define GPIOA_OUTDR REG(0x4001080C)
#define GPIOB_INDR REG(0x40010C08)
#define GPIOB_OUTDR REG(0x40010C0C)

static unsigned failures;
// Prints "<id> ok|FAIL <value>"; ids are listed in the validation record.
static void check(unsigned id, bool ok, long value) {
    Serial.print(id);
    Serial.print(ok ? " ok " : " FAIL ");
    Serial.println(value);
    failures += !ok;
}
static unsigned highPercent(volatile uint32_t &indr, unsigned bit) {
    delay(2); // a new duty takes effect at the next 1 ms period (compare preload)
    unsigned long high = 0, total = 0, start = micros();
    while (micros() - start < 20000) {
        high += (indr >> bit) & 1;
        total++;
    }
    return high * 100 / total;
}

static volatile unsigned edges;
static void onEdge() { edges++; }

static void testAdc() {
    analogReadResolution(12);
    int vbus = analogRead(WEIRD_PIN_VBUS_SENSE);
    check(1, weirdLastError() == WEIRD_OK && vbus > 300 && vbus < 470, vbus);
    analogRead(WEIRD_PIN_COLUMN);
    check(2, weirdLastError() == WEIRD_NOT_SUPPORTED, weirdLastError());
}

static void testPwm() {
    analogWriteResolution(8);
    analogWrite(WEIRD_PIN_STATUS_LED, 64);
    check(3, weirdLastError() == WEIRD_OK, weirdLastError());
    unsigned p = highPercent(GPIOB_INDR, 12);
    check(4, p >= 20 && p <= 30, p);
#if TESTS != 2
    analogWrite(WEIRD_PIN_STATUS_LED, 192);
    p = highPercent(GPIOB_INDR, 12);
    check(5, p >= 70 && p <= 80, p);
#endif
    analogWrite(WEIRD_PIN_STATUS_LED, 255);
    p = highPercent(GPIOB_INDR, 12);
    analogWrite(WEIRD_PIN_STATUS_LED, 0);
    p = p * 1000 + highPercent(GPIOB_INDR, 12);
    check(6, p == 100000, p); // 100% then 0% duty
#if TESTS != 2
    digitalWrite(WEIRD_PIN_STATUS_LED, HIGH);
    check(8, weirdLastError() == WEIRD_OK && highPercent(GPIOB_INDR, 12) == 100, weirdLastError());
#endif
}

static void togglePull(volatile uint32_t &outdr, unsigned bit, unsigned times) {
    for (unsigned i = 0; i < times; i++) {
        outdr &= ~(1u << bit);
        delay(1);
        outdr |= 1u << bit;
        delay(1);
    }
}
// Port A pull-downs work; on port B only pull-ups do (see the record), so
// PA0 covers EXTI7_0 both ways and PB11 covers EXTI15_8 rising edges.
static void testExti() {
    const pin_size_t pin = 0; // PA0, unconnected
    pinMode(pin, INPUT_PULLUP);
    delay(1);
    edges = 0;
    attachInterrupt(pin, onEdge, CHANGE);
    check(9, weirdLastError() == WEIRD_OK, weirdLastError());
    togglePull(GPIOA_OUTDR, 0, 10);
    check(10, edges == 20, edges);
    attachInterrupt(pin, onEdge, FALLING);
    edges = 0;
    togglePull(GPIOA_OUTDR, 0, 10);
    check(11, edges == 10, edges);
    detachInterrupt(pin);
    edges = 0;
    togglePull(GPIOA_OUTDR, 0, 10);
    check(12, edges == 0, edges);
    attachInterrupt(pin, onEdge, LOW);
    check(13, weirdLastError() == WEIRD_NOT_SUPPORTED, weirdLastError());
    noInterrupts();
    bool masked = weirdLastError() == WEIRD_OK;
    interrupts();
    check(14, masked && weirdLastError() == WEIRD_OK, weirdLastError());
    const pin_size_t high = 43; // PB11, unconnected; line 11
    pinMode(high, INPUT_PULLDOWN);
    attachInterrupt(high, onEdge, RISING);
    edges = 0;
    for (unsigned i = 0; i < 3; i++) {
        GPIOB_OUTDR &= ~(1u << 11);
        delay(400); // leaks low; the port B pull-down has no visible effect
        GPIOB_OUTDR |= 1u << 11;
        delay(5);
    }
    check(15, edges == 3, edges);
    attachInterrupt(pin, onEdge, CHANGE);
    check(16, weirdLastError() == WEIRD_OK, weirdLastError());
    detachInterrupt(pin);
    detachInterrupt(high);
}

static void testUart() {
    weird::Uart uart;
    check(25, uart.begin(2, 3, 2, 1200) == WEIRD_INVALID_ARGUMENT, 0);
    check(26, uart.begin(5, 2, 3, 1200) == WEIRD_NOT_SUPPORTED, 0);
    uint32_t status = uart.begin(2, 2, 3, 1200); // USART2: TX PA2 (side_top), RX PA3
    check(27, status == WEIRD_OK, status);
    delay(12); // enabling TX sends one idle frame (8.3 ms at 1200 baud)
    check(28, (GPIOA_INDR >> 2) & 1, GPIOA_INDR);
    uint8_t zero = 0;
    uart.write(&zero, 1);
    unsigned long start = micros();
    bool low = false;
    while (micros() - start < 2000)
        low |= !((GPIOA_INDR >> 2) & 1);
    check(29, low, 0);
#if TESTS == 8
    check(80, true, REG(0x40004400)); // USART2 STATR
    check(81, true, REG(0x40004408)); // BRR
    check(82, true, REG(0x4000440C)); // CTLR1
    check(83, true, REG(0x40010800)); // GPIOA CFGLR
    check(84, true, REG(0x40010004)); // AFIO PCFR1
    check(85, true, REG(0x4002101C)); // RCC APB1PCENR
    unsigned lows = 0;
    for (int i = 0; i < 4; i++) uart.write(&zero, 1);
    start = micros();
    while (micros() - start < 40000)
        lows += !((GPIOA_INDR >> 2) & 1);
    check(86, true, lows);
#endif
    start = millis();
    while (uart.flush() == WEIRD_WOULD_BLOCK && millis() - start < 100) {}
    check(30, uart.flush() == WEIRD_OK, 0);
    // Send 0x55 into RX by switching PA3's pull at 1200 baud, then 0xA3.
    const uint8_t sent[] = {0x55, 0xa3};
    for (uint8_t byte : sent) {
        uint16_t frame = 0x200 | byte << 1; // start 0, 8 data LSB first, stop 1
        start = micros();
        for (unsigned bit = 0; bit < 10; bit++) {
            while (micros() - start < bit * 833UL) {}
            if ((frame >> bit) & 1)
                GPIOA_OUTDR |= 1u << 3;
            else
                GPIOA_OUTDR &= ~(1u << 3);
        }
        while (micros() - start < 10 * 833UL) {}
    }
    delay(5); // the bytes now wait in the ring, not the 1-byte register
    uint8_t got[4] = {};
    auto r = uart.read(got, sizeof got);
    check(31, r.status == WEIRD_OK && r.value == 2, r.value);
    check(32, got[0] == 0x55 && got[1] == 0xa3, got[0] << 8 | got[1]);
    check(33, uart.end() == WEIRD_OK, 0);
    pinMode(2, INPUT);
    check(34, weirdLastError() == WEIRD_OK, weirdLastError());
}

static void testStorage() {
    weird::Storage s;
    uint32_t status = s.begin();
    check(35, status == WEIRD_OK, status);
    check(36, s.blockSize().value == 256, s.blockSize().value);
    check(37, s.blocks().value == 4, s.blocks().value);
    uint8_t boots = 0;
    s.read(1024 - 256, &boots, 1);
    check(38, true, boots);
    check(39, s.erase(0) == WEIRD_OK, 0);
    uint8_t bytes[8];
    s.read(0, bytes, sizeof bytes);
    check(40, bytes[0] == 0xff && bytes[7] == 0xff, bytes[0]);
    const uint8_t text[] = "weird";
    check(41, s.program(3, text, 5) == WEIRD_OK, 0);
    s.read(0, bytes, sizeof bytes);
    check(42, memcmp(bytes + 3, text, 5) == 0 && bytes[2] == 0xff, bytes[3]);
    const uint8_t clear = 0x00, set = 0xff;
    check(43, s.program(3, &clear, 1) == WEIRD_OK, 0);
    check(44, s.program(3, &set, 1) == WEIRD_IO, 0);
    check(45, s.erase(4) == WEIRD_INVALID_ARGUMENT, 0);
    s.read(4, bytes, 1);
    check(46, bytes[0] == 'e', bytes[0]);
    uint8_t next = boots == 0xff ? 1 : boots + 1;
    s.erase(3);
    check(47, s.program(1024 - 256, &next, 1) == WEIRD_OK, next);
}

// Which pads follow their internal pull (floating on this PCB)?
static void probePulls() {
    const pin_size_t pads[] = {0, 1, 2, 3, 32, 33, 35, 36, 38, 39, 40, 41, 42, 43, 64, 67, 78, 79};
    for (pin_size_t pad : pads) {
        pinMode(pad, INPUT_PULLDOWN);
        delay(2);
        int down = digitalRead(pad);
        pinMode(pad, INPUT_PULLUP);
        delay(2);
        int up = digitalRead(pad);
        pinMode(pad, INPUT);
        check(200 + pad, true, down * 10 + up);
    }
}

static void probeRaw() {
    pinMode(39, INPUT_PULLUP);
    delay(2);
    check(300, true, (GPIOB_INDR >> 7 & 1) * 1000 + (GPIOB_OUTDR >> 7 & 1));
    GPIOB_OUTDR &= ~(1u << 7);
    delay(2);
    check(301, true, (GPIOB_INDR >> 7 & 1) * 1000 + (GPIOB_OUTDR >> 7 & 1));
    check(302, true, GPIOB_OUTDR);
    pinMode(39, INPUT_PULLDOWN);
    delay(2);
    check(303, true, (GPIOB_INDR >> 7 & 1) * 1000 + (GPIOB_OUTDR >> 7 & 1));
    check(304, true, GPIOB_OUTDR);
    check(305, true, REG(0x40010C00));
    pinMode(39, INPUT);
}

// ms until a pad follows its pull (rise from pull-down, fall from pull-up), 999 = never.
static unsigned settle(pin_size_t pad, PinMode from, PinMode to, int want) {
    pinMode(pad, from);
    delay(200);
    pinMode(pad, to);
    for (unsigned ms = 0; ms < 200; ms++) {
        if (digitalRead(pad) == want) return ms;
        delay(1);
    }
    return 999;
}
static void probeSettle() {
    const pin_size_t pads[] = {0, 2, 3, 32, 35, 36, 38, 39, 40, 41, 42, 43, 64};
    for (pin_size_t pad : pads) {
        unsigned rise = settle(pad, INPUT_PULLDOWN, INPUT_PULLUP, HIGH);
        unsigned fall = settle(pad, INPUT_PULLUP, INPUT_PULLDOWN, LOW);
        pinMode(pad, INPUT);
        check(400 + pad, true, rise * 1000 + fall);
    }
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0)
        return;
    if (Serial.read() != 't')
        return;
    failures = 0;
    if (TESTS & 1) testAdc();
    if (TESTS & 2) testPwm();
    if (TESTS & 4) testExti();
    if (TESTS & 8) testUart();
    if (TESTS & 16) testStorage();
    if (TESTS & 32) probePulls();
    if (TESTS & 64) probeRaw();
    if (TESTS & 128) probeSettle();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
