#pragma once
#include <Arduino.h>
#include <api/HardwareI2C.h>

// Explicit controller and physical pad IDs. The global Wire remains unbound
// until setPins(), so it never silently claims a board's touch/console pins.
// begin(address) answers as a target where the platform supports it; the
// onReceive/onRequest callbacks then run from the I2C interrupt, as on AVR.
class TwoWire;
#if !defined(WEIRD_WIRE_SOURCE)
extern "C" inline void weirdWireTargetBegin(TwoWire *wire, uint8_t address);
#endif
class TwoWire final : public arduino::HardwareI2C {
    uint32_t controller, sclPin, sdaPin, frequency = 100000, handle = 0;
    // Only bytes below txSize/rxSize are read. Leaving the buffers without an
    // initializer lets the compiler emit a global TwoWire as static data, so an
    // unused Wire has no constructor keeping it (and the I2C ABI) linked.
    uint8_t tx[256], rx[256];
    size_t txSize = 0, rxSize = 0, rxAt = 0;
    uint8_t address = 0;
    bool transmitting = false, overflow = false, targetMode = false, responding = false;
    void (*receiveCallback)(int) = nullptr;
    void (*requestCallback)(void) = nullptr;
    uint32_t status = WEIRD_OK;
    void error(uint32_t value);
    static void targetReceive(size_t context, const uint8_t *data, uint32_t len);
    static uint32_t targetRequest(size_t context, uint8_t *data, uint32_t capacity);

  public:
    explicit TwoWire(uint32_t index = 0, uint32_t scl = UINT32_MAX, uint32_t sda = UINT32_MAX)
        : controller(index), sclPin(scl), sdaPin(sda) {}
    ~TwoWire() {
        end();
    }
    TwoWire(const TwoWire &) = delete;
    TwoWire &operator=(const TwoWire &) = delete;
    bool setPins(uint32_t scl, uint32_t sda);
    void begin() override;
    // Target mode links only into programs that call begin(address) on a
    // TwoWire: the call inlines to weirdWireTargetBegin, defined below in each
    // calling file. The vtable slot, built in Wire.cpp, reaches it through a
    // weak reference, so begin(address) through an arduino::HardwareI2C
    // pointer in a program that never calls it directly returns
    // WEIRD_NOT_SUPPORTED. On CH32 this keeps the I2C target C ABI group out
    // of sketches that only use Wire as a controller.
#if defined(WEIRD_WIRE_SOURCE)
    void begin(uint8_t address) override;
#else
    __attribute__((always_inline)) void begin(uint8_t address) override {
        weirdWireTargetBegin(this, address);
    }
#endif
    void targetBegin(uint8_t address);
    void end() override;
    void setClock(uint32_t hz) override;
    void beginTransmission(uint8_t target) override;
    uint8_t endTransmission(bool stop) override;
    uint8_t endTransmission() override {
        return endTransmission(true);
    }
    size_t requestFrom(uint8_t target, size_t size, bool stop) override;
    size_t requestFrom(uint8_t target, size_t size) override {
        return requestFrom(target, size, true);
    }
    size_t write(uint8_t value) override;
    size_t write(const uint8_t *data, size_t size) override;
    using arduino::Print::write;
    int available() override {
        return static_cast<int>(rxSize - rxAt);
    }
    int peek() override {
        return available() ? rx[rxAt] : -1;
    }
    int read() override {
        return available() ? rx[rxAt++] : -1;
    }
    void flush() override {}
    // Called with the received count after a controller's write, and before
    // a controller's read; write() inside onRequest builds the reply (at most
    // WEIRD_I2C_TARGET_BUFFER bytes). Both run from the I2C interrupt.
    void onReceive(void (*callback)(int)) override {
        receiveCallback = callback;
        error(WEIRD_OK);
    }
    void onRequest(void (*callback)(void)) override {
        requestCallback = callback;
        error(WEIRD_OK);
    }
    uint32_t lastError() const {
        return status;
    }
};
#if !defined(WEIRD_WIRE_SOURCE)
extern "C" __attribute__((noinline)) inline void weirdWireTargetBegin(TwoWire *wire,
                                                                      uint8_t address) {
    wire->targetBegin(address);
}
#endif
#if defined(WEIRD_CH32) && !defined(WEIRD_CH32_I2C)
// CH32X035G8U6 QFN28 bonds I2C1 only to the USB and SWD pads.
extern TwoWire Wire __attribute__((unavailable("CH32X035G8U6 QFN28 has no usable I2C route")));
#else
extern TwoWire Wire;
#endif
#ifdef WEIRD_DIRETTA
extern TwoWire Wire1;
#endif
