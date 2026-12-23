#pragma once
#include "weird_hal.h"

namespace weird {
// Noncopyable owner. Pin IDs are bank * 32 + pad (A=0, ..., E=4 on D121).
class Pin {
    uint32_t handle = 0;
public:
    Pin() = default;
    Pin(const Pin &) = delete;
    Pin &operator=(const Pin &) = delete;
    ~Pin() { end(); }
    uint32_t begin(uint32_t id, uint32_t mode, bool initial = false) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_gpio_open(id, mode, initial);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    WeirdResult read() const { return weird_gpio_read(handle); }
    uint32_t write(bool high) { return weird_gpio_write(handle, high); }
};
}
