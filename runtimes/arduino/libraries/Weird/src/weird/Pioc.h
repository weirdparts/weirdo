#pragma once
#include <stddef.h>
#include "weird_hal.h"
namespace weird {
// A variable that a PIOC program shares, from its data register `index`.
// `#include "blink.pioc.h"` has one for each variable of blink.rs or blink.asm.
template <class T> struct Shared { uint32_t index; };
template <class T> struct SharedType { using Value = T; };
// A queue of N bytes: from the sketch to the program, and back.
template <size_t N> struct ToPioc { uint32_t index; };
template <size_t N> struct ToHost { uint32_t index; };
// A call of a function that a program marks with #[command], such as
// `encoder::position()`. Pioc::call runs it.
template <class T> struct Command {
    uint8_t number;
    uint8_t index;
    uint8_t length;
    uint8_t arguments[16];
};

// The CH32X035 PIOC co-processor on the board's [pioc] pins. Load a program
// (16-bit words, e.g. from `weirdo pioc asm`), start it, then talk to it
// through the mailbox and the 32 shared data registers. Returns
// WEIRD_NOT_SUPPORTED on boards without [pioc].
class Pioc {
    uint32_t handle = 0;
    // The program has not answered the last call.
    bool called = false;
    WeirdResult invoke(uint8_t number, uint32_t index, const uint8_t *arguments, size_t length,
                       uint32_t timeoutMs) {
        // A call that took too long can still use its arguments.
        uint64_t end = weird_time_now().micros + uint64_t(timeoutMs) * 1000;
        while (called && receive().status == WEIRD_WOULD_BLOCK) {
            if (weird_time_now().micros > end) return WeirdResult{WEIRD_TIMEOUT, 0};
        }
        called = false;
        if (length) {
            auto status = writeData(index, arguments, length);
            if (status != WEIRD_OK) return WeirdResult{status, 0};
        }
        auto reply = transact(number, timeoutMs);
        called = reply.status == WEIRD_TIMEOUT;
        return reply;
    }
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
        called = false;
        return weird_pioc_load(handle, code, static_cast<uint32_t>(words));
    }
    template <size_t N> uint32_t load(const uint16_t (&code)[N]) { return load(code, N); }
    // Load and start, then wait while the program writes the initial values of
    // its shared variables, so that set() right after run() is kept.
    template <size_t N> uint32_t run(const uint16_t (&code)[N]) {
        auto status = load(code);
        if (status == WEIRD_OK) status = start();
        if (status != WEIRD_OK) return status;
        uint64_t end = weird_time_now().micros + 10;
        while (weird_time_now().micros <= end) {}
        return WEIRD_OK;
    }
    // Shared variables, while the program runs.
    template <class T> T get(Shared<T> variable) {
        static_assert(sizeof(T) <= 2, "use get(variable, array)");
        uint8_t bytes[2] = {};
        readData(variable.index, bytes, sizeof(T));
        return static_cast<T>(bytes[0] | bytes[1] << 8);
    }
    template <class T> uint32_t set(Shared<T> variable, typename SharedType<T>::Value value) {
        static_assert(sizeof(T) <= 2, "use set(variable, array)");
        const uint8_t bytes[2] = {static_cast<uint8_t>(value), static_cast<uint8_t>(value >> 8)};
        return writeData(variable.index, bytes, sizeof(T));
    }
    template <size_t N> uint32_t get(Shared<uint8_t[N]> variable, uint8_t (&bytes)[N]) {
        return readData(variable.index, bytes, N);
    }
    template <size_t N> uint32_t set(Shared<uint8_t[N]> variable, const uint8_t (&bytes)[N]) {
        return writeData(variable.index, bytes, N);
    }
    // Run a command of the program and wait up to timeoutMs for what it
    // returns. The first form also tells whether it did, the second gives 0
    // if it did not.
    template <class T> uint32_t call(Command<T> command, T &value, uint32_t timeoutMs = 1000) {
        auto reply =
            invoke(command.number, command.index, command.arguments, command.length, timeoutMs);
        if (reply.status != WEIRD_OK) return reply.status;
        value = sizeof(T) == 2 ? get(Shared<T>{uint32_t(command.index + command.length)})
                               : static_cast<T>(reply.value);
        return WEIRD_OK;
    }
    template <class T> T call(Command<T> command, uint32_t timeoutMs = 1000) {
        T value{};
        call(command, value, timeoutMs);
        return value;
    }
    uint32_t call(Command<void> command, uint32_t timeoutMs = 1000) {
        return invoke(command.number, command.index, command.arguments, command.length, timeoutMs)
            .status;
    }
    // Queues. push() is false when the queue is full, pop() when it is empty.
    template <size_t N> size_t availableForWrite(ToPioc<N> queue) {
        uint8_t counts[2] = {};
        if (readData(queue.index, counts, 2) != WEIRD_OK) return 0;
        uint8_t used = counts[0] - counts[1];
        return used < N ? N - used : 0;
    }
    template <size_t N> bool push(ToPioc<N> queue, uint8_t byte) {
        uint8_t put = 0;
        if (!availableForWrite(queue)) return false;
        readData(queue.index, &put, 1);
        writeData(queue.index + 2 + put % N, byte);
        return writeData(queue.index, uint8_t(put + 1)) == WEIRD_OK;
    }
    // Wait until all bytes are in the queue.
    template <size_t N>
    bool push(ToPioc<N> queue, const uint8_t *bytes, size_t length, uint32_t timeoutMs = 1000) {
        uint64_t end = weird_time_now().micros + uint64_t(timeoutMs) * 1000;
        while (length) {
            if (push(queue, *bytes)) {
                ++bytes;
                --length;
            } else if (weird_time_now().micros > end) {
                return false;
            }
        }
        return true;
    }
    template <size_t N> size_t available(ToHost<N> queue) {
        uint8_t counts[2] = {};
        if (readData(queue.index, counts, 2) != WEIRD_OK) return 0;
        return uint8_t(counts[0] - counts[1]);
    }
    template <size_t N> bool pop(ToHost<N> queue, uint8_t &byte) {
        uint8_t taken = 0;
        if (!available(queue)) return false;
        readData(queue.index + 1, &taken, 1);
        readData(queue.index + 2 + taken % N, &byte, 1);
        return writeData(queue.index + 1, uint8_t(taken + 1)) == WEIRD_OK;
    }
    uint32_t start() { return weird_pioc_start(handle); }
    uint32_t stop() { return weird_pioc_stop(handle); }
    uint32_t reset() {
        called = false;
        return weird_pioc_reset(handle);
    }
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
