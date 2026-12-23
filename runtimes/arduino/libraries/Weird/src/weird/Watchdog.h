#pragma once
#include "weird_hal.h"
namespace weird {
// Closing this owner never stops the watchdog. Keep feeding until a chip reset.
class Watchdog {
    uint32_t handle = 0;
public:
    Watchdog() = default;
    Watchdog(const Watchdog &) = delete;
    Watchdog &operator=(const Watchdog &) = delete;
    ~Watchdog() { if (handle) weird_close(handle); }
    uint32_t begin(uint32_t timeoutMs = 5000) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto r = weird_watchdog_open(timeoutMs);
        if (r.status == WEIRD_OK) handle = r.value;
        return r.status;
    }
    uint32_t feed() { return weird_watchdog_feed(handle); }
};
inline uint32_t reset() { return weird_reset(); }
inline WeirdResult resetFlags() { return weird_reset_flags(); }
}
