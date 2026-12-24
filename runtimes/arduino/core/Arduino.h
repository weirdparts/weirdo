#pragma once
#include <api/ArduinoAPI.h>
#include <api/HardwareSerial.h>
#include "weird_hal.h"

using namespace arduino;

// Wiring APIs have no status return; this exposes their last HAL error.
uint32_t weirdLastError();
// Shared by the compatibility adapters; applications normally only read it.
void weirdSetLastError(uint32_t status);
void analogReadResolution(int bits);
void analogWriteResolution(int bits);
uint32_t touchRead(pin_size_t pin);
void interrupts();
void noInterrupts();
// Low-power modes (weird_power_*). sleep() waits for the next interrupt and
// millis() keeps counting; it fails while interrupts are masked. deepSleep()
// (stop) and standby() stop the clocks until ms elapse (0: no timer) or `pin`,
// set up with pinMode as an input, sees RISING, FALLING or CHANGE. millis()
// does not advance while they sleep. On CH32X035 the USB console detaches
// and re-enumerates afterwards, so flush Serial first, and a running
// watchdog must outlast ms. They return WEIRD_WAKE_* flags, or 0 with
// weirdLastError() set. vddBelow() compares VDD with 2100, 2300, 3000 or
// 4000 mV (CH32X035 PVD) and returns false on error.
namespace weird {
bool sleep();
uint32_t deepSleep(uint32_t ms);
uint32_t deepSleep(uint32_t ms, pin_size_t pin, PinStatus mode);
uint32_t standby(uint32_t ms);
uint32_t standby(uint32_t ms, pin_size_t pin, PinStatus mode);
bool vddBelow(uint32_t millivolts);
} // namespace weird
inline int digitalPinToInterrupt(pin_size_t pin) {
    return pin;
}
#ifndef NOT_AN_INTERRUPT
#define NOT_AN_INTERRUPT (-1)
#endif
#ifndef DEFAULT
#define DEFAULT 0
#endif

class WeirdConsoleSerial final : public arduino::HardwareSerial {
    uint32_t handle = 0;
    int pending = -1;

  public:
    WeirdConsoleSerial() = default;
    WeirdConsoleSerial(const WeirdConsoleSerial &) = delete;
    WeirdConsoleSerial &operator=(const WeirdConsoleSerial &) = delete;
    void begin(unsigned long baud) override;
    void begin(unsigned long baud, uint16_t config) override;
    void end() override;
    int available() override;
    int peek() override;
    int read() override;
    void flush() override;
    size_t write(uint8_t byte) override;
    size_t write(const uint8_t *data, size_t size) override;
    using arduino::Print::write;
    operator bool() override {
        return handle != 0;
    }
};
extern WeirdConsoleSerial Serial;

#ifdef WEIRD_DIRETTA
// The processor's UART n, on the pins of the project's `uartn` core. Received
// bytes wait in a 128-byte buffer.
class WeirdUartSerial final : public arduino::HardwareSerial {
    uint32_t index, handle = 0;
    int pending = -1;

  public:
    explicit WeirdUartSerial(uint32_t uart) : index(uart) {}
    WeirdUartSerial(const WeirdUartSerial &) = delete;
    WeirdUartSerial &operator=(const WeirdUartSerial &) = delete;
    void begin(unsigned long baud) override;
    void begin(unsigned long baud, uint16_t config) override;
    void end() override;
    int available() override;
    int peek() override;
    int read() override;
    void flush() override;
    size_t write(uint8_t byte) override;
    using arduino::Print::write;
    operator bool() override {
        return handle != 0;
    }
};
extern WeirdUartSerial Serial0, Serial1, Serial2, Serial3, Serial4;
constexpr pin_size_t U0_TX = 20, U0_RX = 21;
#endif
