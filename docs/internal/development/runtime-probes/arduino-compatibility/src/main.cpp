#include <Arduino.h>
#include <Wire.h>
#include <SPI.h>
#include <stdlib.h>

static bool passed = true;
static void check(bool condition, const char *name) {
    if (!condition) {
        Serial.print("FAIL: ");
        Serial.println(name);
        passed = false;
    }
}
static void irq() {}
void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    String text("  12.50 widgets  ");
    text.trim();
    check(text == "12.50 widgets" && text.toInt() == 12, "String trim/toInt");
    check(text.toDouble() == 12.5, "String toDouble prefix");
    text.replace("widgets", "pins");
    text.toUpperCase();
    check(text == "12.50 PINS" && text.substring(6) == "PINS", "String mutation");
    check(String(-1234) == "-1234" && String(1.25, 2) == "1.25", "String formatting");
    check(String(" -1.25e2stuff").toDouble() == -125, "String exponent");
    check(String("0x1.8p2").toDouble() == 6, "String hexadecimal float");
    check(String("garbage").toDouble() == 0 && String("1e+bad").toDouble() == 1,
          "String invalid suffix");
    for (unsigned i = 0; i < 1000; ++i) {
        String temporary = String("iteration ") + i;
        check(temporary.startsWith("iteration "), "String allocation reuse");
    }
    auto data = static_cast<uint8_t *>(calloc(256, 1));
    check(data != nullptr, "calloc");
    if (data) {
        for (unsigned i = 0; i < 256; ++i)
            check(data[i] == 0, "calloc zero");
        data[0] = 42;
        auto grown = static_cast<uint8_t *>(realloc(data, 1024));
        check(grown && grown[0] == 42, "realloc");
        free(grown ? grown : data);
    }
    // A failed large request must not poison subsequent String allocations.
    check(malloc(128 * 1024) == nullptr, "bounded heap exhaustion");
    check(String("recovered") == "recovered", "heap recovery");
    auto number = new volatile uint32_t(0x12345678);
    check(*number == 0x12345678, "C++ new");
    delete number;
    // Link and exercise failure paths without commandeering board pads. Physical
    // bus/ADC/PWM/interrupt qualification needs a separately wired fixture.
    Wire.begin();
    check(Wire.lastError() != WEIRD_OK, "unbound Wire refuses pins");
    SPI.begin();
    check(SPI.lastError() != WEIRD_OK, "unbound SPI refuses pins");
    analogRead(160);
    check(weirdLastError() != WEIRD_OK, "invalid ADC pad");
    analogWrite(160, 128);
    check(weirdLastError() != WEIRD_OK, "invalid PWM pad");
    attachInterrupt(160, irq, RISING);
    check(weirdLastError() != WEIRD_OK, "invalid interrupt pad");
    noInterrupts();
    interrupts();
    Serial.println(passed ? "ARDUINO COMPATIBILITY PASS" : "ARDUINO COMPATIBILITY FAIL");
}
void loop() {
    delay(100);
}
