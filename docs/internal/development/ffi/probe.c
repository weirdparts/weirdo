/* Development-only Q343 probe. No arbitrary pad is driven. */
#include "weird_hal.h"
#include <stddef.h>

#ifdef __cplusplus
#define CHECK_LAYOUT static_assert
extern "C" {
#else
#define CHECK_LAYOUT _Static_assert
#endif
CHECK_LAYOUT(sizeof(WeirdResult) == 8, "result ABI");
CHECK_LAYOUT(sizeof(WeirdTime) == 16, "timestamp ABI");
CHECK_LAYOUT(offsetof(WeirdTime, micros) == 8, "timestamp alignment");
volatile uint32_t weird_probe_status;
volatile uint32_t weird_probe_data = 0x12345678;
volatile uint32_t weird_probe_constructor_count;
#ifdef __cplusplus
}
struct ConstructorProof {
    ConstructorProof() {
        if (weird_probe_status == 0 && weird_probe_data == 0x12345678)
            weird_probe_constructor_count = 1;
    }
};
static ConstructorProof proof;
extern "C"
#endif
void weird_foreign_main(void) {
    uint32_t error = 0;
    if (weird_abi_version() != WEIRD_ABI_VERSION) error = 1;
    if (weird_probe_status != 0 || weird_probe_data != 0x12345678) error = 2;
#ifdef __cplusplus
    if (weird_probe_constructor_count != 1) error = 3;
#endif
    /* PA0 belongs to the console; GPIO must fail without changing its mux. */
    if (weird_gpio_open(0, WEIRD_OUTPUT, 0).status != WEIRD_BUSY) error = 4;
    if (weird_gpio_open(UINT32_MAX, WEIRD_INPUT, 0).status != WEIRD_INVALID_ARGUMENT) error = 5;
    WeirdResult uart = weird_console_open();
    if (uart.status != WEIRD_OK) error = 6;
    if (weird_gpio_read(uart.value).status != WEIRD_INVALID_HANDLE) error = 7;
    if (weird_gpio_write(uart.value, 1) != WEIRD_INVALID_HANDLE) error = 7;
    if (weird_close(uart.value) != WEIRD_OK) error = 7;
    if (weird_console_flush(uart.value) != WEIRD_INVALID_HANDLE) error = 7;
    if (weird_release_all() != WEIRD_OK) error = 7;
    uart = weird_console_open();
    if (uart.status != WEIRD_OK) error = 7;
    uint8_t received;
    WeirdResult read = weird_console_read(uart.value, &received, 1);
    if (read.status != WEIRD_OK && read.status != WEIRD_WOULD_BLOCK) error = 7;
    WeirdTime time = weird_time_now();
    if (time.status != WEIRD_OK) error = 8;
    if (weird_delay_us(10) != WEIRD_OK || weird_time_now().micros <= time.micros) error = 9;
    weird_probe_status = error ? error : 0x600d;
    const uint8_t ok[] = "weird-hal C ABI proof OK\r\n";
    const uint8_t failed[] = "weird-hal C ABI proof FAILED\r\n";
    for (;;) {
        const uint8_t *message = error ? failed : ok;
        uint32_t length = error ? sizeof(failed) - 1 : sizeof(ok) - 1;
        uint32_t offset = 0;
        while (offset < length) {
            WeirdResult r = weird_console_write(uart.value, message + offset, length - offset);
            if (r.status != WEIRD_OK && r.status != WEIRD_WOULD_BLOCK) break;
            offset += r.value;
        }
        (void)weird_delay_us(1000000);
    }
}
