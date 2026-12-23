#pragma once
// Arduino Keyboard API over the Weird HAL HID interface (US layout). Needs a
// keyboard report: hid = ["keyboard"] in the board's [usb] table, or in
// [env.NAME.board_overrides.usb] in weird.toml.
#include <Arduino.h>
#include "weird/UsbHid.h"
#ifndef WEIRD_USB_HID_KEYBOARD
#error "Keyboard.h needs hid = [\"keyboard\"] in the board's [usb] configuration (CH32X035 only)"
#endif

#define KEY_LEFT_CTRL 0x80
#define KEY_LEFT_SHIFT 0x81
#define KEY_LEFT_ALT 0x82
#define KEY_LEFT_GUI 0x83
#define KEY_RIGHT_CTRL 0x84
#define KEY_RIGHT_SHIFT 0x85
#define KEY_RIGHT_ALT 0x86
#define KEY_RIGHT_GUI 0x87
// Keys from 0x88 up are HID usage + 0x88.
#define KEY_RETURN 0xB0
#define KEY_ESC 0xB1
#define KEY_BACKSPACE 0xB2
#define KEY_TAB 0xB3
#define KEY_CAPS_LOCK 0xC1
#define KEY_F1 0xC2
#define KEY_F2 0xC3
#define KEY_F3 0xC4
#define KEY_F4 0xC5
#define KEY_F5 0xC6
#define KEY_F6 0xC7
#define KEY_F7 0xC8
#define KEY_F8 0xC9
#define KEY_F9 0xCA
#define KEY_F10 0xCB
#define KEY_F11 0xCC
#define KEY_F12 0xCD
#define KEY_PRINT_SCREEN 0xCE
#define KEY_SCROLL_LOCK 0xCF
#define KEY_PAUSE 0xD0
#define KEY_INSERT 0xD1
#define KEY_HOME 0xD2
#define KEY_PAGE_UP 0xD3
#define KEY_DELETE 0xD4
#define KEY_END 0xD5
#define KEY_PAGE_DOWN 0xD6
#define KEY_RIGHT_ARROW 0xD7
#define KEY_LEFT_ARROW 0xD8
#define KEY_DOWN_ARROW 0xD9
#define KEY_UP_ARROW 0xDA
#define KEY_NUM_LOCK 0xDB
#define KEY_KP_SLASH 0xDC
#define KEY_KP_ASTERISK 0xDD
#define KEY_KP_MINUS 0xDE
#define KEY_KP_PLUS 0xDF
#define KEY_KP_ENTER 0xE0
#define KEY_KP_1 0xE1
#define KEY_KP_2 0xE2
#define KEY_KP_3 0xE3
#define KEY_KP_4 0xE4
#define KEY_KP_5 0xE5
#define KEY_KP_6 0xE6
#define KEY_KP_7 0xE7
#define KEY_KP_8 0xE8
#define KEY_KP_9 0xE9
#define KEY_KP_0 0xEA
#define KEY_KP_DOT 0xEB
#define KEY_MENU 0xED
#define KEY_F13 0xF0
#define KEY_F14 0xF1
#define KEY_F15 0xF2
#define KEY_F16 0xF3
#define KEY_F17 0xF4
#define KEY_F18 0xF5
#define KEY_F19 0xF6
#define KEY_F20 0xF7
#define KEY_F21 0xF8
#define KEY_F22 0xF9
#define KEY_F23 0xFA
#define KEY_F24 0xFB

class Keyboard_ : public Print {
    uint8_t modifiers = 0;
    uint8_t keys[6] = {};
    // (modifier bits, usage) for an Arduino key code.
    static void decode(uint8_t k, uint8_t &modifier, uint8_t &usage) {
        modifier = 0;
        usage = 0;
        if (k >= 0x88) {
            usage = static_cast<uint8_t>(k - 0x88);
        } else if (k >= 0x80) {
            modifier = static_cast<uint8_t>(1u << (k - 0x80));
        } else {
            bool shift;
            usage = weird::hid::asciiUsage(k, shift);
            if (shift) modifier = 0x02;
        }
    }
    size_t report() {
        uint8_t bytes[8] = {modifiers, 0, keys[0], keys[1], keys[2], keys[3], keys[4], keys[5]};
        return weird::hid::send(WEIRD_HID_KEYBOARD, bytes, 8) == WEIRD_OK ? 1 : 0;
    }

public:
    // Layouts other than US English are not provided.
    void begin(const uint8_t *layout = nullptr) {
        (void)layout;
        weird::hid::handle();
    }
    void end() { releaseAll(); }
    size_t press(uint8_t k) {
        uint8_t modifier, usage;
        decode(k, modifier, usage);
        if (!modifier && !usage) {
            setWriteError();
            return 0;
        }
        modifiers |= modifier;
        if (usage) {
            int free = -1;
            for (int i = 5; i >= 0; --i) {
                if (keys[i] == usage) return report();
                if (!keys[i]) free = i;
            }
            if (free < 0) {
                setWriteError();
                return 0;
            }
            keys[free] = usage;
        }
        return report();
    }
    size_t release(uint8_t k) {
        uint8_t modifier, usage;
        decode(k, modifier, usage);
        modifiers &= static_cast<uint8_t>(~modifier);
        for (auto &key : keys)
            if (usage && key == usage) key = 0;
        return report();
    }
    void releaseAll() {
        modifiers = 0;
        for (auto &key : keys) key = 0;
        report();
    }
    size_t write(uint8_t c) override {
        size_t sent = press(c);
        release(c);
        return sent;
    }
    size_t write(const uint8_t *buffer, size_t size) override {
        // Carriage returns are skipped: '\n' alone sends Enter.
        size_t sent = 0;
        for (; size--; ++buffer) {
            if (*buffer == '\r') continue;
            if (!write(*buffer)) break;
            ++sent;
        }
        return sent;
    }
    using Print::write;
    // Host LED state: bit 0 Num Lock, 1 Caps Lock, 2 Scroll Lock.
    uint8_t getLedStatus() { return weird::hid::leds(); }
};
inline Keyboard_ Keyboard;
