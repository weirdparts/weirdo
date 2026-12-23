#pragma once
#include "weird_hal.h"
// Shared HID interface for Keyboard.h, Mouse.h, weird::Gamepad and
// weird::ConsumerControl. The board's [usb] hid list selects the reports;
// sending one it does not offer returns WEIRD_NOT_SUPPORTED.
namespace weird {
namespace hid {
// One handle serves every report; it stays open for the rest of the sketch.
inline uint32_t handle() {
    static uint32_t open;
    if (!open && weird_abi_version() == WEIRD_ABI_VERSION) {
        auto result = weird_usb_hid_open();
        if (result.status == WEIRD_OK) open = result.value;
    }
    return open;
}
// Whether a host has configured the device.
inline bool ready() {
    return handle() && weird_usb_hid_ready(handle()).value != 0;
}
// Send one report, waiting up to about 10 ms while the previous one is
// pending (the host polls every millisecond). Returns at once without a host.
inline uint32_t send(uint32_t report, const uint8_t *data, uint32_t length) {
    if (!handle()) return WEIRD_NOT_SUPPORTED;
    if (!ready()) return WEIRD_WOULD_BLOCK;
    uint32_t status = WEIRD_WOULD_BLOCK;
    for (int attempt = 0; attempt < 100 && status == WEIRD_WOULD_BLOCK; ++attempt) {
        status = weird_usb_hid_send(handle(), report, data, length);
        if (status == WEIRD_WOULD_BLOCK) weird_delay_us(100);
    }
    return status;
}
// Keyboard LED state: bit 0 Num Lock, 1 Caps Lock, 2 Scroll Lock.
inline uint8_t leds() {
    return handle() ? static_cast<uint8_t>(weird_usb_hid_leds(handle()).value) : 0;
}
// US-layout HID usage for an ASCII character; 0 if it has no key.
inline uint8_t asciiUsage(uint8_t c, bool &shift) {
    shift = false;
    if (c >= 'a' && c <= 'z') return static_cast<uint8_t>(0x04 + c - 'a');
    if (c >= 'A' && c <= 'Z') {
        shift = true;
        return static_cast<uint8_t>(0x04 + c - 'A');
    }
    if (c >= '1' && c <= '9') return static_cast<uint8_t>(0x1e + c - '1');
    // Keys 0x2d..0x38 in order, unshifted then shifted; 0x32 (non-US #) is skipped.
    static const char plain[] = "-=[]\\ ;'`,./", shifted[] = "_+{}| :\"~<>?";
    for (uint8_t i = 0; i < 12; ++i) {
        if (i == 5) continue;
        if (c == static_cast<uint8_t>(plain[i])) return static_cast<uint8_t>(0x2d + i);
        if (c == static_cast<uint8_t>(shifted[i])) {
            shift = true;
            return static_cast<uint8_t>(0x2d + i);
        }
    }
    static const char digits[] = "!@#$%^&*()";
    for (uint8_t i = 0; i < 10; ++i) {
        if (c == static_cast<uint8_t>(digits[i])) {
            shift = true;
            return static_cast<uint8_t>(0x1e + i);
        }
    }
    switch (c) {
    case '0': return 0x27;
    case '\n': return 0x28;
    case 0x1b: return 0x29;
    case '\b': return 0x2a;
    case '\t': return 0x2b;
    case ' ': return 0x2c;
    default: return 0;
    }
}
} // namespace hid

// Sixteen buttons (1..16), four axes (X, Y, Z, Rz, -127..127) and a hat
// switch (0 = up, clockwise in 45 degree steps to 7; 8 = centered). Changes
// are sent with send().
class Gamepad {
    uint16_t buttons = 0;
    int8_t axes[4] = {};
    uint8_t hat = 8;

public:
    uint32_t begin() { return hid::handle() ? WEIRD_OK : WEIRD_NOT_SUPPORTED; }
    void press(uint8_t button) {
        if (button >= 1 && button <= 16) buttons |= static_cast<uint16_t>(1u << (button - 1));
    }
    void release(uint8_t button) {
        if (button >= 1 && button <= 16) buttons &= static_cast<uint16_t>(~(1u << (button - 1)));
    }
    void releaseAll() { buttons = 0; }
    void axis(uint8_t index, int8_t value) {
        if (index < 4) axes[index] = value < -127 ? -127 : value;
    }
    void setHat(uint8_t direction) { hat = direction < 8 ? direction : 8; }
    uint32_t send() {
        uint8_t report[7] = {static_cast<uint8_t>(buttons), static_cast<uint8_t>(buttons >> 8),
                             static_cast<uint8_t>(axes[0]), static_cast<uint8_t>(axes[1]),
                             static_cast<uint8_t>(axes[2]), static_cast<uint8_t>(axes[3]),
                             static_cast<uint8_t>(hat < 8 ? hat : 15)};
        return hid::send(WEIRD_HID_GAMEPAD, report, sizeof report);
    }
};

// One consumer-control usage at a time, e.g. 0xe9 Volume Increment,
// 0xea Volume Decrement, 0xcd Play/Pause, 0xe2 Mute.
class ConsumerControl {
public:
    uint32_t begin() { return hid::handle() ? WEIRD_OK : WEIRD_NOT_SUPPORTED; }
    uint32_t press(uint16_t usage) {
        uint8_t report[2] = {static_cast<uint8_t>(usage), static_cast<uint8_t>((usage >> 8) & 3)};
        return hid::send(WEIRD_HID_CONSUMER, report, 2);
    }
    uint32_t release() { return press(0); }
    uint32_t write(uint16_t usage) {
        auto status = press(usage);
        return status == WEIRD_OK ? release() : status;
    }
};
} // namespace weird
