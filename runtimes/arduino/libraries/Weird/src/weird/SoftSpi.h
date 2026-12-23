#pragma once
#include "weird_hal.h"
namespace weird {
// Software SPI bus; the application owns and drives chip select separately.
class SoftSpi {
    uint32_t handle = 0;
public:
    SoftSpi() = default;
    SoftSpi(const SoftSpi &) = delete;
    SoftSpi &operator=(const SoftSpi &) = delete;
    ~SoftSpi() { end(); }
    uint32_t begin(uint32_t sck, uint32_t mosi, uint32_t miso,
                   uint32_t baud = 100000, uint32_t mode = 0, bool lsbFirst = false) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_soft_spi_open(sck, mosi, miso, baud, mode, lsbFirst);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status != WEIRD_BUSY) handle = 0;
        return status;
    }
    WeirdResult transfer(const uint8_t *tx, uint8_t *rx, uint32_t size, uint8_t fill = 0) {
        return weird_spi_transfer(handle, tx, rx, size, fill);
    }
    WeirdResult write(const uint8_t *data, uint32_t size) { return transfer(data, nullptr, size); }
    WeirdResult read(uint8_t *data, uint32_t size, uint8_t fill = 0) { return transfer(nullptr, data, size, fill); }
};
}
