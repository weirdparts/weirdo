#pragma once
#include "weird_hal.h"

namespace weird {
// Explicit general UART owner. This cannot acquire the runtime console.
class Uart {
    uint32_t handle = 0;
public:
    Uart() = default;
    Uart(const Uart &) = delete;
    Uart &operator=(const Uart &) = delete;
    ~Uart() { end(); }
    uint32_t begin(uint32_t index, uint32_t tx, uint32_t rx, uint32_t baud = 115200) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_uart_open(index, tx, rx, baud);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    WeirdResult read(uint8_t *data, uint32_t size) { return weird_uart_read(handle, data, size); }
    WeirdResult write(const uint8_t *data, uint32_t size) { return weird_uart_write(handle, data, size); }
    uint32_t flush() { return weird_uart_flush(handle); }
};
}
