#include <Arduino.h>
#include "wave.pioc.h"

weird::Pioc pioc;
const uint16_t halves[] = {500, 250, 100};

void setup() {
    Serial.begin(115200);
    pioc.begin();
    pioc.run(wave::code);
}

void loop() {
    // The wave goes on while the sketch waits.
    for (uint16_t half : halves) {
        pioc.set(wave::HALF_US, half);
        delay(1000);
        Serial.print(half);
        Serial.print(" us, periods: ");
        Serial.println(pioc.get(wave::PERIODS));
    }
}
