#include <Arduino.h>
#include <weird/Watchdog.h>

// ch32-pico low-power checks through the Arduino API; no wiring needed.
// Send one byte (see README.md). Deep sleeps detach USB: reopen the port and
// send 'r' for their results. Lines are "<id> ok|FAIL|info <value>".

struct Retained {
    uint32_t magic, pending, len;
    uint32_t items[24][3];
};
static const uint32_t MAGIC = 0x50575254;
// Kept across a software reset, so a standby that resets is still reported.
__attribute__((section(".uninit.weird_power_selftest"))) static Retained retained;
static weird::Watchdog watchdog;
static bool feeding;

static void put(uint32_t id, uint32_t ok, uint32_t value) {
    if (retained.len < 24) {
        uint32_t *item = retained.items[retained.len++];
        item[0] = id;
        item[1] = ok;
        item[2] = value;
    }
}
static void check(uint32_t id, bool ok, uint32_t value) {
    put(id, ok, value);
}
static void info(uint32_t id, uint32_t value) {
    put(id, 2, value);
}
static void clear(uint32_t pending) {
    retained.magic = MAGIC;
    retained.pending = pending;
    retained.len = 0;
}
static void print() {
    unsigned failures = 0;
    for (uint32_t i = 0; i < retained.len; i++) {
        uint32_t *item = retained.items[i];
        Serial.print(item[0]);
        Serial.print(item[1] == 0 ? " FAIL " : item[1] == 1 ? " ok " : " info ");
        Serial.println(item[2]);
        failures += item[1] == 0;
    }
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
static void announce(const char *what) {
    Serial.println(what);
    Serial.flush();
    delay(50);
}

// Deep sleep for ms; the result waits in RAM until the host reconnects.
static void timed(uint32_t id, uint32_t ms) {
    clear(id);
    announce("sleeping; USB leaves until the timer wakes");
    uint32_t start = millis();
    uint32_t flags = weird::deepSleep(ms);
    uint32_t paused = millis() - start;
    check(id, flags == WEIRD_WAKE_TIMER, flags);
    check(id + 1, weirdLastError() == WEIRD_OK, weirdLastError());
    // millis() pauses in stop mode; only entry and wake-up time remain.
    check(id + 2, paused < 100, paused);
    retained.pending = 0;
}

static void testVdd() {
    clear(0);
    check(1, !weird::vddBelow(3000) && weirdLastError() == WEIRD_OK, weirdLastError());
    check(2, weird::vddBelow(4000), weirdLastError());
    check(3, !weird::vddBelow(3300) && weirdLastError() == WEIRD_INVALID_ARGUMENT, weirdLastError());
    print();
}

// Refusals happen before the chip sleeps, so USB stays connected.
static void testRefusals() {
    clear(0);
    check(10, weird::deepSleep(0) == 0 && weirdLastError() == WEIRD_INVALID_ARGUMENT, weirdLastError());
    pinMode(5, OUTPUT);
    check(11, weird::deepSleep(1000, 5, FALLING) == 0 && weirdLastError() == WEIRD_INVALID_ARGUMENT,
          weirdLastError());
    pinMode(5, INPUT_PULLUP);
    check(12, weird::deepSleep(1000, 5, LOW) == 0 && weirdLastError() == WEIRD_NOT_SUPPORTED, weirdLastError());
    check(13, weird::standby(1000, 70, FALLING) == 0 && weirdLastError() == WEIRD_INVALID_ARGUMENT,
          weirdLastError());
    // PA1 and PB1 share EXTI line 1.
    pinMode(1, INPUT_PULLUP);
    pinMode(33, INPUT_PULLUP);
    attachInterrupt(33, [] {}, CHANGE);
    check(14, weird::deepSleep(1000, 1, FALLING) == 0 && weirdLastError() == WEIRD_BUSY, weirdLastError());
    detachInterrupt(33);
    pinMode(1, INPUT);
    pinMode(5, INPUT);
    pinMode(33, INPUT);
    print();
}

// Light sleep keeps USB and millis() running; any interrupt wakes it.
static void testLightSleep() {
    clear(0);
    Serial.println("send any byte within 2 s");
    uint32_t start = millis(), wakes = 0;
    while (Serial.available() <= 0 && millis() - start < 2000) {
        if (!weird::sleep())
            break;
        wakes++;
    }
    uint32_t took = millis() - start;
    check(30, weirdLastError() == WEIRD_OK, weirdLastError());
    check(31, Serial.available() > 0, took);
    info(32, wakes);
    while (Serial.available() > 0)
        Serial.read();
    noInterrupts();
    bool masked = weird::sleep();
    uint32_t error = weirdLastError();
    interrupts();
    check(33, !masked && error == WEIRD_BUSY, error);
    print();
}

// A pin source is armed but not triggered: the timer wakes the chip.
static void testPinAndTimer() {
    clear(40);
    pinMode(0, INPUT_PULLUP);
    announce("sleeping 2 s with PA0 armed; USB leaves");
    uint32_t flags = weird::deepSleep(2000, 0, FALLING);
    check(40, flags == WEIRD_WAKE_TIMER, flags);
    check(41, digitalRead(0) == HIGH, weirdLastError());
    pinMode(0, INPUT);
    retained.pending = 0;
}

static void testStandby() {
    clear(50);
    announce("standby 2 s; USB leaves");
    uint32_t start = millis();
    uint32_t flags = weird::standby(2000);
    // Reached only if standby resumes like stop, keeping SRAM.
    check(50, flags == WEIRD_WAKE_TIMER, flags);
    info(51, millis() - start);
    info(52, 1); // resumed
    retained.pending = 0;
}

static void testWatchdog() {
    clear(60);
    check(60, watchdog.begin(3000) == WEIRD_OK, weirdLastError());
    feeding = true;
    check(61, weird::deepSleep(5000) == 0 && weirdLastError() == WEIRD_BUSY, weirdLastError());
    check(62, weird::deepSleep(3100) == 0 && weirdLastError() == WEIRD_BUSY, weirdLastError());
    watchdog.feed();
    announce("sleeping 1 s under a 3 s watchdog; USB leaves");
    uint32_t flags = weird::deepSleep(1000);
    watchdog.feed();
    check(63, flags == WEIRD_WAKE_TIMER, flags);
    retained.pending = 0;
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    if (retained.magic != MAGIC || retained.len > 24) {
        clear(0);
    } else if (retained.pending == 50) {
        // Standby reset the chip instead of resuming.
        check(52, false, 0);
        info(53, weird::resetFlags().value);
        retained.pending = 0;
    } else if (retained.pending) {
        check(retained.pending + 9, false, weird::resetFlags().value);
        retained.pending = 0;
    }
}

void loop() {
    if (feeding)
        watchdog.feed();
    if (Serial.available() <= 0)
        return;
    switch (Serial.read()) {
    case 'f':
        Serial.print("9 info ");
        Serial.println(weird::resetFlags().value);
        break;
    case 'r':
        print();
        break;
    case 'v':
        testVdd();
        break;
    case 'e':
        testRefusals();
        break;
    case 'z':
        testLightSleep();
        break;
    case 'a':
        timed(20, 1000);
        break;
    case 'b':
        timed(23, 5000);
        break;
    case 'c':
        timed(26, 12000);
        break;
    case 'p':
        testPinAndTimer();
        break;
    case 's':
        testStandby();
        break;
    case 'g':
        testWatchdog();
        break;
    }
}
