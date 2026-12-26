#include <Arduino.h>
#include "dht22.pioc.h"

weird::Pioc pioc;

void setup() {
    Serial.begin(115200);
    pioc.begin();
    pioc.run(dht22::code);
}

void loop() {
    // The sensor needs two seconds between measurements.
    delay(2000);
    if (!pioc.call(dht22::measure())) {
        Serial.println("No answer. Is the data pin on PC18?");
        return;
    }
    uint16_t raw = pioc.get(dht22::TEMPERATURE);
    float celsius = (raw & 0x7fff) / 10.0;
    Serial.print(raw & 0x8000 ? -celsius : celsius);
    Serial.print(" C, ");
    Serial.print(pioc.get(dht22::HUMIDITY) / 10.0);
    Serial.println(" %");
}
