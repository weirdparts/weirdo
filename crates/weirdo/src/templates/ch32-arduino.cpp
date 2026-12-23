#include <Arduino.h>

// Echo USB serial input. Named board pins appear as WEIRD_PIN_<ROLE>.
void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
#ifdef LED_BUILTIN
    pinMode(LED_BUILTIN, OUTPUT);
#endif
}

void loop() {
    while (Serial.available() > 0) {
        Serial.write(Serial.read());
    }
#ifdef LED_BUILTIN
    static unsigned long last = 0;
    if (millis() - last >= 500) {
        last = millis();
        digitalWrite(LED_BUILTIN, digitalRead(LED_BUILTIN) == HIGH ? LOW : HIGH);
    }
#endif
}
