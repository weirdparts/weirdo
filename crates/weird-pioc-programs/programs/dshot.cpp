#include <Arduino.h>
#include "dshot.pioc.h"

// Take the propeller off before you try this.
weird::Pioc pioc;

void setup() {
    pioc.begin();
    pioc.run(dshot::code);
    // The controller wants to see a stopped motor first.
    delay(2000);
}

void loop() {
    // Turn slowly for two seconds, then rest for two.
    bool turn = millis() % 4000 < 2000;
    pioc.call(dshot::throttle(turn ? 100 : 0));
    delay(50);
}
