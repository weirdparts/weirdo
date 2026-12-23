#pragma once
#include "weird_hal.h"

namespace weird {
class Display {
    uint32_t handle = 0;
    WeirdDisplayInfo info{};
public:
    Display() = default;
    Display(const Display &) = delete;
    Display &operator=(const Display &) = delete;
    ~Display() { end(); }
    uint32_t begin(uint32_t index = 0) {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto opened = weird_display_open(index);
        if (opened.status != WEIRD_OK) return opened.status;
        handle = opened.value;
        info = weird_display_info(handle);
        if (info.status != WEIRD_OK) {
            auto status = info.status;
            end();
            return status;
        }
        return info.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) { handle = 0; info = {}; }
        return status;
    }
    uint32_t width() const { return info.width; }
    uint32_t height() const { return info.height; }
    uint32_t clear(uint16_t color) { return fillRect(0, 0, width(), height(), color); }
    uint32_t fillRect(int32_t x, int32_t y, uint32_t w, uint32_t h, uint16_t color) {
        return weird_display_fill_rect(handle, x, y, w, h, color);
    }
    uint32_t present() { return weird_display_present(handle); }
    // Synchronous copy. Source may be unaligned and is never retained for DMA.
    uint32_t blitRgb565(const uint8_t *data, uint32_t bytes, int32_t x, int32_t y,
                       uint32_t w, uint32_t h, uint32_t stride) {
        return weird_display_blit_rgb565(handle, x, y, w, h, stride, data, bytes);
    }
};


}
