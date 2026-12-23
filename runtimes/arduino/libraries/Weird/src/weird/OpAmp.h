#pragma once
#include "weird_hal.h"

namespace weird {
// Op-amp owner (CH32X035 OPA1/OPA2). gain 0 uses `negative` as the inverting
// input pad (external feedback, or an open-loop comparator); gain 4/8/16/32
// is the internal PGA with negative = WEIRD_NO_PIN, or gain 16 with
// negative = PA1 to return the PGA ladder to PA1. Pins are pad IDs.
class OpAmp {
    uint32_t handle = 0;
public:
    OpAmp() = default;
    OpAmp(const OpAmp &) = delete;
    OpAmp &operator=(const OpAmp &) = delete;
    ~OpAmp() { end(); }
    uint32_t begin(uint32_t unit, uint32_t positive, uint32_t negative, uint32_t output,
                   uint32_t gain = 0) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_opamp_open(unit, positive, negative, output, gain);
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    // Raw 12-bit ADC sample of the output pad; NOT_SUPPORTED on PB5.
    WeirdResult read() const { return weird_opamp_read(handle); }
};
}
