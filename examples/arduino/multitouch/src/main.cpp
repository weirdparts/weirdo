#include <weird/Display.h>
#include <weird/Touch.h>
#include <weird/Time.h>

weird::Display display;
weird::Touch touch;
constexpr uint16_t blue = 0x001f;
constexpr uint16_t colors[] = {0xffe0, 0x07ff, 0xf81f, 0x07e0, 0xf800};
weird::TouchReport previous[2]{};
unsigned back = 0;

void check(uint32_t status) {
    if (status != WEIRD_OK) {
        // Stop on a hardware error; never draw into a buffer still in scanout.
        for (;;) {}
    }
}

void setup() {
    check(display.begin());
    check(touch.begin());
    // Initialize both physical buffers before keeping separate marker histories.
    for (unsigned i = 0; i < 2; ++i) {
        check(display.clear(blue));
        check(display.present());
    }
}

void loop() {
    auto report = touch.read();
    if (report.status == WEIRD_WOULD_BLOCK) {
        check(weird::time::sleepMs(10));
        return;
    }
    check(report.status);
    // Erase all old markers in this buffer before drawing any new ones.
    for (uint32_t i = 0; i < previous[back].count; ++i) {
        const auto &finger = previous[back].contacts[i];
        check(display.fillRect(int32_t(finger.x) - 12, int32_t(finger.y) - 12,
                               25, 25, blue));
    }
    for (uint32_t i = 0; i < report.count; ++i) {
        const auto &finger = report.contacts[i];
        check(display.fillRect(int32_t(finger.x) - 12, int32_t(finger.y) - 12,
                               25, 25, colors[finger.id % 5]));
    }
    check(display.present());
    // Advance history only after the display retires the old front buffer.
    previous[back] = report;
    back ^= 1;
}
