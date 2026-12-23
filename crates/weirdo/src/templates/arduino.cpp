#include <Arduino.h>

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    Serial.println("Hello from Arduino over weird-hal");
    delay(1000);
}
