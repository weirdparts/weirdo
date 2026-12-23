#pragma once
// MIDIUSB-compatible API over the Weird HAL USB-MIDI function: 4-byte
// USB-MIDI 1.0 event packets on cable 0. Needs midi = true in the board's
// [usb] table, or in [env.NAME.board_overrides.usb] in weird.toml.
#include "weird_hal.h"
#ifndef WEIRD_USB_MIDI
#error "MIDIUSB.h needs midi = true in the board's [usb] configuration (CH32X035 only)"
#endif

typedef struct {
    uint8_t header;
    uint8_t byte1;
    uint8_t byte2;
    uint8_t byte3;
} midiEventPacket_t;

class MIDI_ {
    static uint32_t handle() {
        static uint32_t open;
        if (!open && weird_abi_version() == WEIRD_ABI_VERSION) {
            auto result = weird_usb_midi_open();
            if (result.status == WEIRD_OK) open = result.value;
        }
        return open;
    }

public:
    // The next packet, or one with header 0 when none is waiting.
    midiEventPacket_t read() {
        auto result = weird_usb_midi_receive(handle());
        uint32_t v = result.status == WEIRD_OK ? result.value : 0;
        return {static_cast<uint8_t>(v), static_cast<uint8_t>(v >> 8),
                static_cast<uint8_t>(v >> 16), static_cast<uint8_t>(v >> 24)};
    }
    // Queue a packet, waiting up to about 10 ms for the previous one.
    // Returns WEIRD_OK, or WOULD_BLOCK when no host is reading.
    uint32_t sendMIDI(midiEventPacket_t packet) {
        uint32_t v = packet.header | uint32_t(packet.byte1) << 8 | uint32_t(packet.byte2) << 16 |
                     uint32_t(packet.byte3) << 24;
        uint32_t status = WEIRD_WOULD_BLOCK;
        for (int attempt = 0; attempt < 100 && status == WEIRD_WOULD_BLOCK; ++attempt) {
            status = weird_usb_midi_send(handle(), v);
            if (status == WEIRD_WOULD_BLOCK) weird_delay_us(100);
        }
        return status;
    }
    // Packets are sent as they are queued.
    void flush() {}
    // Whole packets from `buffer`; returns the bytes sent.
    size_t write(const uint8_t *buffer, size_t size) {
        size_t sent = 0;
        for (; sent + 4 <= size; sent += 4) {
            const uint8_t *p = buffer + sent;
            if (sendMIDI({p[0], p[1], p[2], p[3]}) != WEIRD_OK) break;
        }
        return sent;
    }
};
inline MIDI_ MidiUSB;
