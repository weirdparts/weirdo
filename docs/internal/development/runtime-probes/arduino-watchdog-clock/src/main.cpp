#include <Arduino.h>
#include <weird/Watchdog.h>

// Read-only register observations belong to this internal D121 diagnostic.
// The public owner performs every watchdog write.
static uint32_t reg(uintptr_t offset) {
    return *reinterpret_cast<volatile const uint32_t *>(0x19000000 + offset);
}
static void check(bool ok) {
    if (!ok) {
        Serial.println("WATCHDOG_CLOCK_FAIL");
        Serial.flush();
        for (;;) {}
    }
}

void setup() {
    Serial.begin(115200);
    {
        weird::Watchdog maximum;
        check(maximum.begin(60000) == WEIRD_OK);
        check(reg(0x48) == 1920000);
        Serial.println("WATCHDOG_MAX_THRESHOLD_PASS 1920000");
    }
    weird::Watchdog watchdog;
    check(watchdog.begin(2000) == WEIRD_OK);
    check(reg(0x48) == 64000);
    // Reconfiguration clears the running counter asynchronously too. Sampling
    // immediately can subtract the previous configuration's counter value.
    delayMicroseconds(100);
    for (unsigned i = 0; i < 6; ++i) {
        const auto start = micros();
        const auto before = reg(0x04);
        delay(500);
        const auto after = reg(0x04);
        const uint32_t elapsed = micros() - start;
        const uint32_t ticks = after - before;
        const uint64_t actual = uint64_t(ticks) * 1000000;
        const uint64_t expected = uint64_t(elapsed) * 32000;
        const uint64_t error = actual > expected ? actual - expected : expected - actual;
        Serial.print("WATCHDOG_SAMPLE ticks="); Serial.print(ticks);
        Serial.print(" elapsed_us="); Serial.print(elapsed);
        Serial.print(" before="); Serial.print(before);
        Serial.print(" after="); Serial.println(after);
        // These clocks share the nominal oscillator. This checks their ratio,
        // not crystal/oscillator accuracy against an independent reference.
        check(elapsed >= 500000 && error <= expected / 200);
        check(watchdog.feed() == WEIRD_OK);
        delayMicroseconds(100); // documented clear latency is one 32 kHz tick
    }
    Serial.println("WATCHDOG_CLOCK_PASS; EXPIRE_NEXT 2000ms");
    Serial.flush();
    check(watchdog.feed() == WEIRD_OK);
    for (;;) {}
}
void loop() {}
