#pragma once
#include "weird_hal.h"

// Platform monotonic timing. No peripheral is acquired by these functions.
namespace weird::time {
inline uint32_t sleepMs(uint32_t ms) {
    if (ms > UINT32_MAX / 1000) return WEIRD_INVALID_ARGUMENT;
    return weird_delay_us(ms * 1000);
}
}
