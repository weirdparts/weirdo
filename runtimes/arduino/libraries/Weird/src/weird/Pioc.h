#pragma once
#include <stddef.h>
#include "weird_hal.h"
namespace weird {
// The CH32X035 PIOC co-processor on the board's [pioc] pins. Load a program
// (16-bit words, e.g. from `weirdo pioc asm`), start it, then talk to it
// through the mailbox and the 32 shared data registers. Returns
// WEIRD_NOT_SUPPORTED on boards without [pioc].
class Pioc {
    uint32_t handle = 0;
public:
    Pioc() = default;
    Pioc(const Pioc &) = delete;
    Pioc &operator=(const Pioc &) = delete;
    ~Pioc() { end(); }
    uint32_t begin() {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_pioc_open();
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status != WEIRD_BUSY) handle = 0;
        return status;
    }
    // Reset, copy and verify a program; start() runs it.
    uint32_t load(const uint16_t *code, size_t words) {
        return weird_pioc_load(handle, code, static_cast<uint32_t>(words));
    }
    template <size_t N> uint32_t load(const uint16_t (&code)[N]) { return load(code, N); }
    uint32_t start() { return weird_pioc_start(handle); }
    uint32_t stop() { return weird_pioc_stop(handle); }
    uint32_t reset() { return weird_pioc_reset(handle); }
    uint32_t writeSram(uint32_t word, const uint16_t *data, size_t words) {
        return weird_pioc_write_sram(handle, word, data, static_cast<uint32_t>(words));
    }
    uint32_t writeData(uint32_t index, const uint8_t *bytes, size_t length) {
        return weird_pioc_write_data(handle, index, bytes, static_cast<uint32_t>(length));
    }
    uint32_t writeData(uint32_t index, uint8_t value) { return writeData(index, &value, 1); }
    uint32_t readData(uint32_t index, uint8_t *bytes, size_t length) {
        return weird_pioc_read_data(handle, index, bytes, static_cast<uint32_t>(length));
    }
    // Nonblocking mailbox: WEIRD_WOULD_BLOCK until the program is ready.
    uint32_t send(uint8_t byte) { return weird_pioc_send(handle, byte); }
    WeirdResult receive() { return weird_pioc_receive(handle); }
    // Send a command and wait up to timeoutMs for the reply (value). Replies
    // nobody collected are discarded first: a program waiting for the host
    // to read one cannot take the next command.
    WeirdResult transact(uint8_t command, uint32_t timeoutMs = 1000) {
        uint64_t end = weird_time_now().micros + uint64_t(timeoutMs) * 1000;
        while (receive().status == WEIRD_OK) {}
        uint32_t status;
        while ((status = send(command)) == WEIRD_WOULD_BLOCK) {
            while (receive().status == WEIRD_OK) {}
            if (weird_time_now().micros > end) return WeirdResult{WEIRD_TIMEOUT, 0};
        }
        if (status != WEIRD_OK) return WeirdResult{status, 0};
        for (;;) {
            auto reply = receive();
            if (reply.status != WEIRD_WOULD_BLOCK) return reply;
            if (weird_time_now().micros > end) return WeirdResult{WEIRD_TIMEOUT, 0};
        }
    }
    // Bits: 0 interrupt request, 1 reply waiting, 2 sent byte unread, 3 running.
    WeirdResult status() { return weird_pioc_status(handle); }
    uint32_t id() const { return handle; }
};

// N WS2812/NeoPixel LEDs on PIOC IO0, Adafruit_NeoPixel-style. The PIOC
// times every bit, so interrupts and USB cannot disturb the waveform.
template <size_t N> class NeoPixel {
    Pioc pioc;
    uint8_t rgb[N * 3] = {};
    uint8_t wire[N * 3] = {};
    uint8_t level = 255;
public:
    uint32_t begin() { return pioc.begin(); }
    uint32_t end() { return pioc.end(); }
    static constexpr uint32_t Color(uint8_t r, uint8_t g, uint8_t b) {
        return uint32_t(r) << 16 | uint32_t(g) << 8 | b;
    }
    constexpr size_t numPixels() const { return N; }
    void setPixelColor(size_t i, uint8_t r, uint8_t g, uint8_t b) {
        if (i >= N) return;
        rgb[i * 3] = r;
        rgb[i * 3 + 1] = g;
        rgb[i * 3 + 2] = b;
    }
    void setPixelColor(size_t i, uint32_t c) { setPixelColor(i, c >> 16, c >> 8, c); }
    uint32_t getPixelColor(size_t i) const {
        return i < N ? Color(rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2]) : 0;
    }
    void fill(uint32_t c) {
        for (size_t i = 0; i < N; ++i) setPixelColor(i, c);
    }
    void clear() { fill(0); }
    void setBrightness(uint8_t b) { level = b; }
    uint8_t getBrightness() const { return level; }
    // Send the colours (GRB on the wire) and wait for the strip to latch.
    uint32_t show() {
        for (size_t i = 0; i < N; ++i) {
            wire[i * 3] = uint16_t(rgb[i * 3 + 1]) * (level + 1) >> 8;
            wire[i * 3 + 1] = uint16_t(rgb[i * 3]) * (level + 1) >> 8;
            wire[i * 3 + 2] = uint16_t(rgb[i * 3 + 2]) * (level + 1) >> 8;
        }
        return weird_pioc_neopixel_show(pioc.id(), wire, sizeof wire);
    }
};
}
