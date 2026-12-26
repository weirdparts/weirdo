// Calls the PIOC's driver, so that the runtime has it.
#include <Arduino.h>
#include <weird/Pioc.h>

static weird::NeoPixel<1> strip;
static weird::Pioc pioc;
static const uint16_t code[] = {0, 0};

void setup() {
    strip.begin();
    strip.show();
    strip.end();
    pioc.begin();
    pioc.run(code);
    pioc.writeSram(2, code, 2);
    pioc.set(weird::Shared<uint8_t>{0}, 1);
    pioc.stop();
    pioc.reset();
}

void loop() {
    Serial.println(pioc.get(weird::Shared<uint8_t>{0}));
    Serial.println(pioc.transact(1).value);
    Serial.println(pioc.status().value);
    Serial.println(pioc.call(weird::Command<uint16_t>{1, 0, 0, {}}));
    pioc.push(weird::ToPioc<4>{0}, 1);
    uint8_t byte;
    pioc.pop(weird::ToHost<4>{6}, byte);
}
