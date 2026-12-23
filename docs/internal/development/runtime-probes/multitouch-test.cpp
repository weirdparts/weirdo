// Run the actual sketch against alternating buffers, then compare every frame
// with an independent full redraw. No hardware or foreign firmware is executed.
#include "weird/Display.h"
#include "weird/Touch.h"
#include <algorithm>
#include <array>
#include <cassert>
#include <cstdio>

void setup();
void loop();
namespace {
constexpr unsigned width = 480, height = 272;
using Frame = std::array<uint16_t, width * height>;
Frame buffers[2], expected;
unsigned back = 0, presents = 0, painted = 0;
bool started = false;
WeirdTouchReport report{};
constexpr uint16_t palette[] = {0xffe0, 0x07ff, 0xf81f, 0x07e0, 0xf800};

void fill(Frame &frame, int x, int y, unsigned w, unsigned h, uint16_t color) {
    for (int row = std::max(0, y); row < std::min(int(height), y + int(h)); ++row)
        for (int col = std::max(0, x); col < std::min(int(width), x + int(w)); ++col)
            frame[row * width + col] = color;
}
}
extern "C" uint32_t weird_abi_version() { return WEIRD_ABI_VERSION; }
extern "C" WeirdResult weird_display_open(uint32_t index) { assert(index == 0); return {WEIRD_OK, 101}; }
extern "C" WeirdResult weird_touch_open(uint32_t index) { assert(index == 0); return {WEIRD_OK, 202}; }
extern "C" uint32_t weird_close(uint32_t handle) { assert(handle == 101 || handle == 202); return WEIRD_OK; }
extern "C" WeirdDisplayInfo weird_display_info(uint32_t handle) { assert(handle == 101); return {WEIRD_OK, width, height}; }
extern "C" WeirdTouchReport weird_touch_poll(uint32_t handle) { assert(handle == 202); return report; }
extern "C" uint32_t weird_delay_us(uint32_t) { return WEIRD_OK; }
extern "C" uint32_t weird_display_fill_rect(uint32_t handle, int32_t x, int32_t y, uint32_t w,
                                           uint32_t h, uint32_t color) {
    assert(handle == 101);
    painted += w * h;
    fill(buffers[back], x, y, w, h, uint16_t(color));
    return WEIRD_OK;
}
extern "C" uint32_t weird_display_present(uint32_t handle) {
    assert(handle == 101);
    expected.fill(0x001f);
    if (started) {
        assert(report.status == WEIRD_OK);
        assert(painted <= 10 * 25 * 25);
        for (unsigned i = 0; i < report.count; ++i) {
            const auto &c = report.contacts[i];
            fill(expected, int(c.x) - 12, int(c.y) - 12, 25, 25, palette[c.id % 5]);
        }
    }
    assert(buffers[back] == expected);
    back ^= 1;
    ++presents;
    painted = 0;
    return WEIRD_OK;
}
int main() {
    buffers[0].fill(0xa55a);
    buffers[1].fill(0x5aa5);
    setup();
    assert(presents == 2);
    started = true;
    for (unsigned frame = 0; frame < 100; ++frame) {
        // Corners, overlaps, reordered IDs, partial releases and empty reports.
        report = {};
        report.count = frame % 6;
        for (unsigned i = 0; i < report.count; ++i) {
            unsigned id = (frame + i) % 5;
            unsigned x = frame % 3 == 0 ? (i % 2 ? 479 : 0) : 230 + id * 5;
            unsigned y = frame % 3 == 0 ? (i % 2 ? 0 : 271) : 126 + id * 5;
            report.contacts[i] = {id, x, y};
        }
        loop();
        assert(presents == frame + 3);
        report.status = WEIRD_WOULD_BLOCK;
        loop();
        assert(presents == frame + 3);
    }
    std::puts("PASS: Arduino frames match full redraw; updates paint at most 6250 pixels");
}
