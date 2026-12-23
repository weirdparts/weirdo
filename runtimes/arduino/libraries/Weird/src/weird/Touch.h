#pragma once
#include "weird_hal.h"

namespace weird {
using Contact = WeirdContact;
using TouchReport = WeirdTouchReport;
class Touch {
    uint32_t handle = 0;
public:
    Touch() = default;
    Touch(const Touch &) = delete;
    Touch &operator=(const Touch &) = delete;
    ~Touch() { end(); }
    uint32_t begin(uint32_t index = 0) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto opened = weird_touch_open(index);
        if (opened.status == WEIRD_OK) handle = opened.value;
        return opened.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) handle = 0;
        return status;
    }
    TouchReport read() { return weird_touch_poll(handle); }
};
}
