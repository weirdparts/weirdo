#include <Arduino.h>
#include <weird/Watchdog.h>

void setup() {
    Serial.begin(115200);
    const auto flags = weird::resetFlags();
    if (flags.status != WEIRD_OK) {
        Serial.println("RESET_FLAGS_FAIL");
        for (;;) delay(1000);
    }
    Serial.print("ARDUINO_RESET_FLAGS ");
    Serial.println(flags.value);
    Serial.println("ARDUINO_RESET_NEXT");
    Serial.flush();
    delay(250);
    weird::reset();
    Serial.println("RESET_RETURNED_FAIL");
}
void loop() { delay(1000); }
