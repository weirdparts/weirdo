#pragma once
// Arduino Mouse API over the Weird HAL HID interface. Needs a mouse report:
// hid = ["mouse"] in the board's [usb] table, or in
// [env.NAME.board_overrides.usb] in weird.toml.
#include "weird/UsbHid.h"
#ifndef WEIRD_USB_HID_MOUSE
#error "Mouse.h needs hid = [\"mouse\"] in the board's [usb] configuration (CH32X035 only)"
#endif

#define MOUSE_LEFT 1
#define MOUSE_RIGHT 2
#define MOUSE_MIDDLE 4
#define MOUSE_BACK 8
#define MOUSE_FORWARD 16
#define MOUSE_ALL (MOUSE_LEFT | MOUSE_RIGHT | MOUSE_MIDDLE)

class Mouse_ {
    uint8_t buttons = 0;
    void buttonsTo(uint8_t value) {
        if (value != buttons) {
            buttons = value;
            move(0, 0, 0);
        }
    }

public:
    void begin() { weird::hid::handle(); }
    void end() { buttonsTo(0); }
    void click(uint8_t b = MOUSE_LEFT) {
        buttons = b;
        move(0, 0, 0);
        buttons = 0;
        move(0, 0, 0);
    }
    void move(signed char x, signed char y, signed char wheel = 0) {
        auto clamp = [](signed char v) { return static_cast<uint8_t>(v < -127 ? -127 : v); };
        uint8_t report[4] = {static_cast<uint8_t>(buttons & 31), clamp(x), clamp(y), clamp(wheel)};
        weird::hid::send(WEIRD_HID_MOUSE, report, 4);
    }
    void press(uint8_t b = MOUSE_LEFT) { buttonsTo(static_cast<uint8_t>(buttons | b)); }
    void release(uint8_t b = MOUSE_LEFT) { buttonsTo(static_cast<uint8_t>(buttons & ~b)); }
    bool isPressed(uint8_t b = MOUSE_LEFT) { return (buttons & b) != 0; }
};
inline Mouse_ Mouse;
