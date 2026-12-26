#include <Arduino.h>
#include "uart.pioc.h"

// Everything that you type goes out on PC18. What comes in on PC19 shows here.
weird::Pioc pioc;

void setup() {
    Serial.begin(115200);
    pioc.begin();
    pioc.run(uart::code);
}

void loop() {
    if (Serial.available() && pioc.availableForWrite(uart::TX)) {
        pioc.push(uart::TX, Serial.read());
    }
    uint8_t byte;
    while (pioc.pop(uart::RX, byte)) {
        Serial.write(byte);
    }
}
