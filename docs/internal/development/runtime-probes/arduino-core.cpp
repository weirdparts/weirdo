#include <Arduino.h>
#include <Wire.h>
#include <SPI.h>
#include <cassert>
#include <cstring>
extern "C" void *weird_arduino_malloc(size_t);
extern "C" void *weird_arduino_realloc(void *, size_t);
extern "C" void *weird_arduino_calloc(size_t, size_t);
extern "C" void weird_arduino_free(void *);
extern "C" void weird_test_gpio_interrupt(uint32_t);
static unsigned irqCount;
static void countIrq() {
    ++irqCount;
}
static void countParam(void *value) {
    ++*static_cast<unsigned *>(value);
}
extern "C" uint32_t weird_test_install(void);
int main() {
    assert(weird_test_install() == WEIRD_OK);
    Serial.begin(WEIRD_CONSOLE_BAUD);
    assert(Serial);
    assert(Serial.println(42) == 4);
    assert(Serial.available() == 1 && Serial.peek() == '4');
    char bytes[4];
    assert(Serial.readBytes(bytes, 4) == 4);
    assert(std::memcmp(bytes, "42\r\n", 4) == 0);
    Serial.flush();
    assert(Serial.getWriteError() == 0);
    assert(Serial.read() == -1);
    Serial.end();
    assert(!Serial);
    Serial.begin(9600);
    assert(!Serial && Serial.getWriteError() == WEIRD_NOT_SUPPORTED);
    pinMode(2, OUTPUT);
    assert(weirdLastError() == WEIRD_OK);
    digitalWrite(2, HIGH);
    assert(digitalRead(2) == HIGH);
    pinMode(2, OUTPUT_OPENDRAIN);
    assert(weirdLastError() == WEIRD_NOT_SUPPORTED);
    assert(digitalRead(2) == HIGH); // failed mode selection preserves ownership
    pinMode(0, OUTPUT);
    assert(weirdLastError() == WEIRD_BUSY);
    pinMode(2, INPUT_PULLUP);
    assert(digitalRead(2) == HIGH);
    digitalWrite(2, LOW);
    assert(digitalRead(2) == LOW);
    auto before = millis();
    delay(10);
    assert(static_cast<uint32_t>(millis() - before) == 10);
    auto us = micros();
    delayMicroseconds(12);
    assert(static_cast<uint32_t>(micros() - us) == 12);
    TwoWire bus(0, 8, 9);
    bus.begin();
    assert(bus.lastError() == WEIRD_OK);
    bus.beginTransmission(0x50);
    assert(bus.write(0x12) == 1);
    assert(bus.endTransmission(false) == 0);
    assert(bus.requestFrom(0x50, 3) == 3);
    assert(bus.available() == 3 && bus.peek() == 0);
    assert(bus.read() == 0 && bus.read() == 1 && bus.read() == 2 && bus.read() == -1);
    bus.beginTransmission(0x51);
    bus.write(1);
    assert(bus.endTransmission() == 2);
    bus.beginTransmission(0x50);
    uint8_t oversized[257] = {};
    assert(bus.write(oversized, sizeof(oversized)) == 256);
    assert(bus.endTransmission() == 1);
    bus.beginTransmission(0x50);
    assert(bus.endTransmission() == 0);
    bus.beginTransmission(0x51);
    assert(bus.endTransmission() == 2);
    bus.beginTransmission(0x50);
    assert(bus.endTransmission(false) == 4 && bus.lastError() == WEIRD_NOT_SUPPORTED);
    bus.setClock(400000);
    assert(bus.lastError() == WEIRD_OK);
    bus.setClock(1000000);
    assert(bus.lastError() == WEIRD_NOT_SUPPORTED);
    bus.beginTransmission(0x50);
    bus.write(1);
    assert(bus.endTransmission() == 0); // rejected settings preserved the owner
    assert(!bus.setPins(8, 9));
    bus.end();
    assert(Wire.setPins(8, 9));
    Wire.begin();
    assert(Wire.lastError() == WEIRD_OK);
    Wire.end();
    String text("  12.50 widgets  ");
    text.trim();
    assert(text == "12.50 widgets" && text.toInt() == 12);
    assert(text.substring(0, 5).toDouble() == 12.5);
    text.replace("widgets", "pins");
    text.toUpperCase();
    assert(text == "12.50 PINS" && text.lastIndexOf('I') == 7);
    String number(-1234);
    assert(number == "-1234");
    String fraction(1.25, 2);
    assert(fraction == "1.25");
    String joined = String("pin ") + 42;
    assert(joined == "pin 42");
    assert(String(" -1.25e2stuff").toDouble() == -125);
    assert(String("1e+bad").toDouble() == 1);
    assert(String("garbage").toDouble() == 0);
    assert(String("0x1.8p2").toDouble() == 6);
    auto memory = static_cast<uint8_t *>(weird_arduino_malloc(32));
    assert(memory && reinterpret_cast<uintptr_t>(memory) % 16 == 0);
    for (unsigned i = 0; i < 32; ++i)
        memory[i] = i;
    assert(!weird_arduino_realloc(memory, SIZE_MAX));
    auto grown = static_cast<uint8_t *>(weird_arduino_realloc(memory, 1024));
    assert(grown);
    for (unsigned i = 0; i < 32; ++i)
        assert(grown[i] == i);
    weird_arduino_free(grown);
    assert(!weird_arduino_calloc(SIZE_MAX, 2));
    for (unsigned i = 0; i < 1000; ++i) {
        auto zeroed = static_cast<uint8_t *>(weird_arduino_calloc(1024, 1));
        assert(zeroed);
        for (unsigned j = 0; j < 1024; ++j)
            assert(zeroed[j] == 0);
        weird_arduino_free(zeroed);
    }
    auto big = weird_arduino_malloc(60 * 1024);
    assert(big);
    assert(!weird_arduino_malloc(8192));
    weird_arduino_free(big);
    WeirdSPI spi(1, 10, 11, 12);
    spi.begin();
    assert(spi.lastError() == WEIRD_OK);
    spi.beginTransaction(SPISettings(1000000, LSBFIRST, SPI_MODE3));
    assert(spi.lastError() == WEIRD_OK && spi.transfer16(0x1234) == 0x1234);
    spi.beginTransaction(SPISettings());
    assert(spi.lastError() == WEIRD_BUSY);
    spi.endTransaction();
    spi.beginTransaction(SPISettings(0, MSBFIRST, SPI_MODE0));
    assert(spi.lastError() == WEIRD_INVALID_ARGUMENT);
    spi.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
    uint8_t duplex[5000];
    for (unsigned i = 0; i < 5000; ++i)
        duplex[i] = i;
    spi.transfer(duplex, sizeof(duplex));
    assert(spi.lastError() == WEIRD_OK);
    for (unsigned i = 0; i < 5000; ++i)
        assert(duplex[i] == static_cast<uint8_t>(i));
    spi.endTransaction();
    spi.usingInterrupt(4);
    interrupts();
    spi.beginTransaction(SPISettings());
    assert(spi.lastError() == WEIRD_OK && weird_interrupts_set(0).value == 0);
    spi.beginTransaction(SPISettings());
    assert(spi.lastError() == WEIRD_BUSY);
    spi.endTransaction();
    assert(weird_interrupts_set(0).value == 1);
    spi.beginTransaction(SPISettings());
    spi.endTransaction();
    assert(weird_interrupts_set(0).value == 0); // preserve already-masked state
    interrupts();
    spi.beginTransaction(SPISettings(0, MSBFIRST, SPI_MODE0));
    assert(spi.lastError() == WEIRD_INVALID_ARGUMENT);
    assert(weird_interrupts_set(0).value == 1); // failure restores prior state
    spi.notUsingInterrupt(4);
    spi.end();
    pinMode(10, OUTPUT);
    assert(weirdLastError() == WEIRD_OK);
    analogReadResolution(12);
    assert(analogRead(4) == 2048);
    analogReadResolution(10);
    assert(analogRead(4) == 512);
    analogReadResolution(16);
    assert(analogRead(4) == 32768);
    analogReadResolution(17);
    assert(weirdLastError() == WEIRD_INVALID_ARGUMENT);
    analogReference(99);
    assert(weirdLastError() == WEIRD_NOT_SUPPORTED);
    analogReference(DEFAULT);
    assert(weirdLastError() == WEIRD_OK);
    analogWrite(20, 128);
    assert(weirdLastError() == WEIRD_OK);
    analogWrite(20, 255);
    assert(weirdLastError() == WEIRD_OK);
    analogWrite(20, 256);
    assert(weirdLastError() == WEIRD_INVALID_ARGUMENT);
    digitalWrite(20, LOW);
    assert(weirdLastError() == WEIRD_OK && digitalRead(20) == LOW);
    analogWrite(21, 128);
    assert(digitalRead(21) == HIGH); // non-PWM fallback
    pinMode(4, INPUT_PULLUP);        // release ADC before attaching IRQ
    attachInterrupt(digitalPinToInterrupt(4), countIrq, RISING);
    assert(weirdLastError() == WEIRD_OK);
    weird_test_gpio_interrupt(4);
    assert(irqCount == 1);
    detachInterrupt(4);
    weird_test_gpio_interrupt(4);
    assert(irqCount == 1);
    unsigned paramCount = 0;
    attachInterruptParam(4, countParam, CHANGE, &paramCount);
    weird_test_gpio_interrupt(4);
    assert(paramCount == 1);
    pinMode(4, OUTPUT);
    weird_test_gpio_interrupt(4);
    assert(paramCount == 1);
    pinMode(4, INPUT_PULLUP); // the interrupt is still attached
    assert(weirdLastError() == WEIRD_OK);
    weird_test_gpio_interrupt(4);
    assert(paramCount == 2);
    pinMode(4, OUTPUT);
    detachInterrupt(4);
    pinMode(4, INPUT);
    weird_test_gpio_interrupt(4);
    assert(paramCount == 2);
    pinMode(10, INPUT); // return SPI route, then check saved interrupt state
    auto wrongKind = weird_gpio_open(22, WEIRD_OUTPUT, 0).value;
    assert(weird_spi_transfer(wrongKind, nullptr, nullptr, 0, 0).status == WEIRD_INVALID_HANDLE);
    assert(weird_close(wrongKind) == WEIRD_OK);
    interrupts();
    assert(weird_interrupts_set(0).value == 1);
    assert(weird_interrupts_set(0).value == 0);
    interrupts();
}
