#pragma once
#include "weird_hal.h"

namespace weird {
// Comparator owner (CH32X035 CMP1-CMP3). The fixed output pad (PA1, PB2,
// PB3) is claimed and driven high while positive is above negative.
class Comparator {
    uint32_t handle = 0;
    static void call(size_t function) { reinterpret_cast<void (*)()>(function)(); }
public:
    enum Edge : uint32_t { Falling = 0, Rising = 1, Change = 4 };
    Comparator() = default;
    Comparator(const Comparator &) = delete;
    Comparator &operator=(const Comparator &) = delete;
    ~Comparator() { end(); }
    uint32_t begin(uint32_t unit, uint32_t positive, uint32_t negative, bool hysteresis = false) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_comparator_open(unit, positive, negative, hysteresis);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    // value 1 while positive is above negative.
    WeirdResult read() const { return weird_comparator_read(handle); }
    // Runs from the EXTI interrupt with interrupts masked. Rising means
    // positive crossed above negative.
    uint32_t attach(void (*callback)(), Edge edge = Change) {
        if (!callback) return WEIRD_INVALID_ARGUMENT;
        return weird_comparator_irq(handle, edge, call, reinterpret_cast<size_t>(callback));
    }
    uint32_t detach() { return weird_comparator_irq(handle, 0, nullptr, 0); }
};
}
