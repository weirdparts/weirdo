#include <Arduino.h>
#include "hx711.pioc.h"

weird::Pioc pioc;

void setup() {
    Serial.begin(115200);
    pioc.begin();
    pioc.run(hx711::code);
}

void loop() {
    if (pioc.available(hx711::VALUES) < 3) return;
    uint8_t low, middle, high;
    pioc.pop(hx711::VALUES, low);
    pioc.pop(hx711::VALUES, middle);
    pioc.pop(hx711::VALUES, high);
    int32_t value = low | int32_t(middle) << 8 | int8_t(high) * 65536;
    Serial.println(value);
}
