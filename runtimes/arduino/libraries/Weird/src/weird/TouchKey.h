#pragma once
#include "weird_hal.h"

namespace weird {
// Debounced touch key on an ADC pad (CH32X035 TKEY). begin() calibrates the
// charge time to put the untouched pad near 60% of full scale, and the first
// touched() sample after begin(), configure(), calibrate() or setTiming()
// seeds the baseline: keep the pad untouched then. touchRead(pin) gives raw
// counts, calibrated the same way when the pin is first used.
class TouchKey {
    uint32_t handle = 0;
public:
    TouchKey() = default;
    TouchKey(const TouchKey &) = delete;
    TouchKey &operator=(const TouchKey &) = delete;
    ~TouchKey() { end(); }
    uint32_t begin(uint32_t pin) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_touchkey_open(pin);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    // Threshold in raw counts from the baseline; debounce in samples.
    uint32_t configure(uint32_t threshold, uint32_t debounce = 3) {
        return weird_touchkey_configure(handle, threshold, debounce);
    }
    // value = charge time | untouched reading << 16; WEIRD_IO if out of range.
    WeirdResult calibrate() { return weird_touchkey_calibrate(handle); }
    uint32_t setTiming(uint32_t charge, uint32_t discharge = 8) {
        return weird_touchkey_set_timing(handle, charge, discharge);
    }
    WeirdResult read() { return weird_touchkey_read(handle); }
    WeirdResult touched() { return weird_touchkey_touched(handle); }
};
}
