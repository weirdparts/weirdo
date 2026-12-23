#include <Arduino.h>

// D2 blinks twice a second. Change this to 500 for one blink a second.
const unsigned long halfPeriod = 250;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
    static unsigned long last;
    static bool lit;
    if (millis() - last >= halfPeriod) {
        last = millis();
        lit = !lit;
        digitalWrite(LED_BUILTIN, lit ? HIGH : LOW);
    }

    // Send ? from the Serial tab to check which sketch is running.
    while (Serial.available()) {
        int key = Serial.read();
        if (key == '?') Serial.println("Hello from Diretta");
        else Serial.write(key);
    }
}
