#include <Arduino.h>

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    pinMode(LED_BUILTIN, OUTPUT);
    digitalWrite(LED_BUILTIN, LOW);
}

void loop() {
    if (Serial.available()) {
        int key = Serial.read();
        if (key == '1') digitalWrite(LED_BUILTIN, HIGH);
        if (key == '0') digitalWrite(LED_BUILTIN, LOW);
    }
}
