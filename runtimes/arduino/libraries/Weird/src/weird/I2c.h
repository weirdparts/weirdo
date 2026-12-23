#pragma once
#include "weird_hal.h"

namespace weird {
class I2c {
    uint32_t handle = 0;
public:
    I2c() = default;
    I2c(const I2c &) = delete;
    I2c &operator=(const I2c &) = delete;
    ~I2c() { end(); }
    uint32_t begin(uint32_t index, uint32_t scl, uint32_t sda, uint32_t frequency = 100000) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_i2c_open(index, scl, sda, frequency);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        // Close revokes the handle even when the HAL has to retain a faulted bus.
        if (status != WEIRD_BUSY) handle = 0;
        return status;
    }
    uint32_t writeRead(uint32_t address, const uint8_t *tx, uint32_t txSize,
                       uint8_t *rx, uint32_t rxSize) {
        return weird_i2c_segment(handle, address, tx, txSize, rx, rxSize, 1);
    }
    uint32_t write(uint32_t address, const uint8_t *data, uint32_t size) {
        return writeRead(address, data, size, nullptr, 0);
    }
    uint32_t read(uint32_t address, uint8_t *data, uint32_t size) {
        return writeRead(address, nullptr, 0, data, size);
    }
};
}
