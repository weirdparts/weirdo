#include <Arduino.h>
#include <Wire.h>

// Verified Q343 onboard wiring; display/touch adapters are disabled in this probe.
constexpr pin_size_t TouchReset = 3 * 32 + 23, TouchIrq = 3 * 32 + 22;
constexpr pin_size_t Backlight = 4 * 32 + 12;
TwoWire touchBus(1, 2, 3);
volatile uint32_t edges = 0;

void require(bool condition, const char *message) {
    if (condition) return;
    Serial.print("FAIL: ");
    Serial.println(message);
    for (;;) delay(1000);
}
void edge() { edges = edges + 1; }
void readRegister(uint16_t reg, uint8_t *bytes, size_t length) {
    touchBus.beginTransmission(0x5d);
    touchBus.write(static_cast<uint8_t>(reg >> 8));
    touchBus.write(static_cast<uint8_t>(reg));
    require(touchBus.endTransmission(false) == 0, "held I2C write");
    require(touchBus.requestFrom(0x5d, length, true) == length, "I2C read");
    for (size_t i = 0; i < length; ++i) bytes[i] = touchBus.read();
}
void acknowledgeTouch() {
    touchBus.beginTransmission(0x5d);
    const uint8_t bytes[] = {0x81, 0x4e, 0};
    touchBus.write(bytes, sizeof(bytes));
    require(touchBus.endTransmission() == 0, "touch acknowledgement");
}
void setup() {
    Serial.begin(115200);
    pinMode(TouchReset, OUTPUT);
    digitalWrite(TouchReset, LOW);
    delay(10);
    pinMode(TouchIrq, OUTPUT);
    digitalWrite(TouchIrq, LOW);
    delay(2);
    digitalWrite(TouchReset, HIGH);
    delay(5);
    pinMode(TouchReset, INPUT_PULLUP);
    delay(50);
    pinMode(TouchIrq, INPUT_PULLUP);
    require(weirdLastError() == WEIRD_OK, "touch GPIO setup");
    touchBus.begin();
    require(touchBus.lastError() == WEIRD_OK, "I2C open");
    const uint32_t rates[] = {100000, 400000};
    for (uint32_t hz : rates) {
        touchBus.setClock(hz);
        require(touchBus.lastError() == WEIRD_OK, "I2C clock");
        touchBus.beginTransmission(0x5d);
        require(touchBus.endTransmission() == 0, "empty address probe");
        for (unsigned i = 0; i < 20; ++i) {
            uint8_t id[4];
            readRegister(0x8140, id, sizeof(id));
            require(id[0] == '9' && id[1] == '1' && id[2] == '1', "GT911 ID");
        }
        Serial.print("WIRE_PASS ");
        Serial.println(hz);
    }
    analogReadResolution(12);
    for (unsigned i = 0; i < 8; ++i) {
        int value = analogRead(4);
        require(weirdLastError() == WEIRD_OK && value >= 0 && value <= 4095, "ADC conversion");
    }
    pinMode(4, INPUT);
    Serial.println("ADC_CONVERSION_PASS");
    analogWriteResolution(8);
    const int duties[] = {0, 32, 255};
    for (unsigned i = 0; i < 2; ++i) {
        for (int duty : duties) {
            analogWrite(Backlight, duty);
            require(weirdLastError() == WEIRD_OK, "PWM configuration");
            delay(600);
        }
    }
    pinMode(Backlight, OUTPUT);
    digitalWrite(Backlight, HIGH);
    Serial.println("PWM_CONFIGURATION_PASS");
    attachInterrupt(digitalPinToInterrupt(TouchIrq), edge, CHANGE);
    require(weirdLastError() == WEIRD_OK, "GPIO interrupt registration");
    Serial.println("TOUCH_IRQ_READY: touch, move and release");
    unsigned reports = 0;
    bool released = false;
    unsigned long start = millis();
    while (millis() - start < 180000) {
        uint8_t status;
        readRegister(0x814e, &status, 1);
        if (status & 0x80) {
            unsigned count = status & 15;
            require(count <= 5, "touch count");
            if (count) ++reports;
            else if (reports) released = true;
            acknowledgeTouch();
        }
        if (reports && released && edges) break;
        delay(10);
    }
    detachInterrupt(digitalPinToInterrupt(TouchIrq));
    require(weirdLastError() == WEIRD_OK && reports && released && edges, "touch/IRQ sequence");
    Serial.print("GPIO_IRQ_PASS ");
    Serial.print(edges);
    Serial.print(' ');
    Serial.println(reports);
    touchBus.end();
    Serial.println("ARDUINO_PERIPHERAL_PROBE_PASS");
}
void loop() { delay(1000); }
