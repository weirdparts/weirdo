// Size probe, not an Arduino platform. No sketch preprocessing or heap support.
#include "Print.h"
#include "weird_hal.h"

class ConsolePrint final : public arduino::Print {
    uint32_t handle;
public:
    explicit ConsolePrint(uint32_t handle) : handle(handle) {}
    using Print::write;
    size_t write(uint8_t byte) override { return write(&byte, 1); }
    size_t write(const uint8_t *bytes, size_t length) override {
        size_t sent = 0;
        while (sent < length) {
            size_t remaining = length - sent;
            uint32_t chunk = remaining > 4096 ? 4096 : remaining;
            WeirdResult result = weird_console_write(handle, bytes + sent, chunk);
            sent += result.value;
            if (result.status != WEIRD_OK && result.status != WEIRD_WOULD_BLOCK) {
                setWriteError(1);
                break;
            }
        }
        return sent;
    }
    void flush() override {
        uint32_t result;
        do { result = weird_console_flush(handle); } while (result == WEIRD_WOULD_BLOCK);
        if (result != WEIRD_OK) setWriteError(1);
    }
};

extern "C" [[noreturn]] void weird_foreign_main() {
    WeirdResult opened = weird_console_open();
    if (opened.status != WEIRD_OK) for (;;) {}
    ConsolePrint output(opened.value);
    for (unsigned count = 0;; ++count) {
        output.print("ArduinoCore-API Print over Rust: ");
        output.println(count);
        output.flush();
        if (output.getWriteError() || weird_delay_us(1000000) != WEIRD_OK) for (;;) {}
    }
}
