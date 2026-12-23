#include <Arduino.h>

// The board keeps blinking when the browser closes the serial connection.
static unsigned long interval = 500;
static unsigned long last;
static bool lit;

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
    pinMode(LED_BUILTIN, OUTPUT);
    digitalWrite(LED_BUILTIN, LOW);
}

void loop() {
    if (Serial.available()) {
        int key = Serial.read();
        switch (key) {
            case '0': case '1':
                interval = 0;
                lit = key == '1';
                Serial.println(lit ? "D1 on" : "D1 off");
                break;
            case 's': case 'f':
                interval = key == 's' ? 500 : 250;
                lit = true;
                Serial.println(interval == 500 ? "D1 blinking at 1 Hz" : "D1 blinking at 2 Hz");
                break;
            case '\n': case '\r':
                return;
            default:
                Serial.write(key);
                return;
        }
        last = millis();
        digitalWrite(LED_BUILTIN, lit ? HIGH : LOW);
    }
    if (interval && millis() - last >= interval) {
        last = millis();
        lit = !lit;
        digitalWrite(LED_BUILTIN, lit ? HIGH : LOW);
    }
}
