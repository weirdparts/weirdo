#pragma once
#include <Arduino.h>
#include <api/HardwareSPI.h>

class WeirdSPI final : public arduino::HardwareSPI {
    uint32_t controller, sckPin, mosiPin, misoPin, handle = 0, status = WEIRD_OK;
    bool transaction = false;
    uint32_t registeredIrqs[5] = {};
    bool masked = false;
    uint32_t priorIrqs = 0;
    SPISettings settings;
    void error(uint32_t value) {
        status = value;
        weirdSetLastError(value);
    }

  public:
    explicit WeirdSPI(uint32_t index = 1, uint32_t sck = UINT32_MAX, uint32_t mosi = UINT32_MAX,
                      uint32_t miso = UINT32_MAX)
        : controller(index), sckPin(sck), mosiPin(mosi), misoPin(miso) {}
    ~WeirdSPI() override {
        end();
    }
    WeirdSPI(const WeirdSPI &) = delete;
    WeirdSPI &operator=(const WeirdSPI &) = delete;
    bool setPins(uint32_t sck, uint32_t mosi, uint32_t miso);
    void begin() override;
    void end() override;
    void beginTransaction(SPISettings config) override;
    void endTransaction() override;
    uint8_t transfer(uint8_t value) override;
    uint16_t transfer16(uint16_t value) override;
    void transfer(void *buffer, size_t count) override;
    // Conservatively mask all IRQs during a transaction when any user ISR is
    // registered. Restore the caller's previous state at endTransaction().
    void usingInterrupt(int interrupt) override;
    void notUsingInterrupt(int interrupt) override;
    void attachInterrupt() override {
        error(WEIRD_NOT_SUPPORTED);
    }
    void detachInterrupt() override {
        error(WEIRD_NOT_SUPPORTED);
    }
    uint32_t lastError() const {
        return status;
    }
};
extern WeirdSPI SPI;
