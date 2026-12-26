#include <Arduino.h>
#include "leds.pioc.h"

weird::Pioc pioc;

void setup() {
    pioc.begin();
    pioc.run(leds::code);
}

void loop() {
    // The light runs on while the sketch waits.
    pioc.call(leds::color(255, 80, 0));
    delay(2000);
    pioc.call(leds::color(0, 40, 255));
    delay(2000);
}
