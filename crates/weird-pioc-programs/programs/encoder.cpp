#include <Arduino.h>
#include "encoder.pioc.h"

weird::Pioc pioc;

void setup() {
    Serial.begin(115200);
    pioc.begin();
    pioc.run(encoder::code);
}

void loop() {
    // The PIOC counts on while the sketch waits.
    int16_t steps = pioc.call(encoder::position());
    Serial.print("Clicks: ");
    Serial.println(steps / 4);
    delay(200);
}
