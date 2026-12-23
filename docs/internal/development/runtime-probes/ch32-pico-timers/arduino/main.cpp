#include <Arduino.h>

// ch32-pico Arduino checks for TIM2 analogWrite routes and SysTick-backed
// micros/millis; needs no wiring. Pad levels are read back from INDR.
// Send 't' for "<id> ok|FAIL|info <value>" lines and PASSED/FAILED <n>;
// 'c' prints "clock <micros> <millis>" for comparison with the host clock.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))
#define GPIOA_INDR REG(0x40010808)
#define GPIOB_INDR REG(0x40010C08)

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
static bool level(pin_size_t pad) {
    return ((pad < 32 ? GPIOA_INDR : GPIOB_INDR) >> (pad % 32)) & 1;
}
static unsigned highPercent(pin_size_t pad) {
    delay(2); // a new duty takes effect at the next 1 ms period
    unsigned long high = 0, total = 0, start = micros();
    while (micros() - start < 20000) {
        high += level(pad);
        total++;
    }
    return high * 100 / total;
}
static unsigned risingEdges(pin_size_t pad, unsigned long us) {
    unsigned edges = 0;
    bool last = level(pad);
    unsigned long start = micros();
    while (micros() - start < us) {
        bool now = level(pad);
        edges += now && !last;
        last = now;
    }
    return edges;
}

static void testPwm() {
    analogWriteResolution(8);
    // 1-4: PA0 and PA2 on TIM2 remap 0 (CH1, CH3).
    analogWrite(0, 64);
    check(1, weirdLastError() == WEIRD_OK, weirdLastError());
    unsigned p = highPercent(0);
    check(2, p >= 20 && p <= 30, p);
    analogWrite(2, 192);
    p = highPercent(2);
    check(3, weirdLastError() == WEIRD_OK && p >= 70 && p <= 80, p);
    unsigned f = risingEdges(0, 100000);
    check(4, f >= 98 && f <= 102, f);
    // 5: PA12 needs TIM2 remap 5 while remap 0 runs.
    analogWrite(12, 128);
    check(5, weirdLastError() == WEIRD_BUSY, weirdLastError());
    // 6-7: PA1 (CH2) joins at remap 0.
    analogWrite(1, 128);
    p = highPercent(1);
    check(6, weirdLastError() == WEIRD_OK && p >= 45 && p <= 55, p);
    analogWrite(1, 255);
    p = highPercent(1);
    analogWrite(1, 0);
    p = p * 1000 + highPercent(1);
    check(7, p == 100000, p);
    // 8-9: PA6 takes TIM3 remap 0; PA3 (TIM3 remap 3) falls back to TIM2 CH4.
    analogWrite(6, 128);
    check(8, weirdLastError() == WEIRD_OK, weirdLastError());
    analogWrite(3, 64);
    p = highPercent(3);
    check(9, weirdLastError() == WEIRD_OK && p >= 20 && p <= 30, p);
    // 10: PA4, TIM3 remap 3 only, is still busy.
    analogWrite(4, 64);
    check(10, weirdLastError() == WEIRD_BUSY, weirdLastError());
    const pin_size_t used[] = {0, 1, 2, 3, 6};
    for (pin_size_t pad : used)
        pinMode(pad, INPUT);
    // 11-12: with TIM2 idle, PA12 and PA13 (CH2, CH3) run at remap 5.
    analogWrite(12, 64);
    analogWrite(13, 192);
    unsigned a = highPercent(12), b = highPercent(13);
    check(11, weirdLastError() == WEIRD_OK && a >= 20 && a <= 30, a);
    check(12, b >= 70 && b <= 80, b);
    pinMode(12, INPUT);
    pinMode(13, INPUT);
    // 13: PB3 (the status LED), CH3 at remap 2.
    analogWrite(35, 128);
    p = highPercent(35);
    check(13, weirdLastError() == WEIRD_OK && p >= 45 && p <= 55, p);
    pinMode(35, OUTPUT);
    digitalWrite(35, LOW);
    check(14, weirdLastError() == WEIRD_OK, weirdLastError());
}

static void testTime() {
    // 20: micros and millis agree and advance across delay(100).
    unsigned long us = micros(), ms = millis();
    delay(100);
    long dus = micros() - us, dms = millis() - ms;
    check(20, dus >= 100000 && dus < 101000, dus);
    check(21, dms >= 100 && dms <= 101, dms);
    // 22: delayMicroseconds(500) lasts at least 500 us and overshoots by no
    // more than its own polling: each micros()/delay poll costs one read of
    // the time (`cost`, info 24), and the interval spans about three of them.
    unsigned long cost = micros();
    for (unsigned i = 0; i < 100; i++)
        micros();
    cost = (micros() - cost) / 101;
    info(24, cost);
    us = micros();
    delayMicroseconds(500);
    dus = micros() - us;
    check(22, dus >= 500 && dus <= long(500 + 3 * cost + 20), dus);
    // 23: micros never steps backwards.
    unsigned back = 0;
    unsigned long last = micros();
    for (unsigned i = 0; i < 50000; i++) {
        unsigned long now = micros();
        back += now - last > 0x80000000UL;
        last = now;
    }
    check(23, back == 0, back);
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0)
        return;
    int command = Serial.read();
    if (command == 'c') {
        unsigned long us = micros(), ms = millis();
        Serial.print("clock ");
        Serial.print(us);
        Serial.print(' ');
        Serial.println(ms);
        return;
    }
    if (command != 't')
        return;
    failures = 0;
    testTime();
    testPwm();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
