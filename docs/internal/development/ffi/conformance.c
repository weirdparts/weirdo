#include "weird_hal.h"
#include <assert.h>
#include <stddef.h>
#include <string.h>

#ifdef __cplusplus
#define CHECK_LAYOUT static_assert
extern "C" uint32_t weird_test_install(void);
extern "C" uint32_t weird_test_i2c_target(const uint8_t *, uint32_t, uint8_t *, uint32_t);
#else
#define CHECK_LAYOUT _Static_assert
extern uint32_t weird_test_install(void);
extern uint32_t weird_test_i2c_target(const uint8_t *, uint32_t, uint8_t *, uint32_t);
#endif
CHECK_LAYOUT(sizeof(WeirdResult) == 8, "result layout");
CHECK_LAYOUT(offsetof(WeirdResult, value) == 4, "result offset");
CHECK_LAYOUT(sizeof(WeirdTime) == 16, "time layout");
CHECK_LAYOUT(offsetof(WeirdTime, micros) == 8, "time offset");
CHECK_LAYOUT(sizeof(WeirdContact) == 12, "contact layout");
CHECK_LAYOUT(sizeof(WeirdTouchReport) == 68, "touch layout");
CHECK_LAYOUT(sizeof(WeirdDisplayInfo) == 12, "display layout");
CHECK_LAYOUT(sizeof(WeirdUsbPdStatus) == 32, "usb-pd status layout");
CHECK_LAYOUT(offsetof(WeirdUsbPdStatus, max_millivolts) == 28, "usb-pd status offset");
static uint8_t target_received[4];
static uint32_t target_received_len = UINT32_MAX;
static void target_receive(size_t context, const uint8_t *data, uint32_t len) {
    assert(context == 42 && len <= sizeof target_received);
    memcpy(target_received, data, len);
    target_received_len = len;
}
static uint32_t target_request(size_t context, uint8_t *data, uint32_t capacity) {
    assert(context == 42 && capacity >= 2);
    data[0] = 0x5a;
    data[1] = 0xa5;
    return 2;
}

int main(void) {
    assert(weird_abi_version() == WEIRD_ABI_VERSION);
    assert(weird_console_open().status == WEIRD_NOT_INITIALIZED);
    assert(weird_time_now().status == WEIRD_NOT_INITIALIZED);
    assert(weird_touch_open(0).status == WEIRD_NOT_INITIALIZED);
    assert(weird_display_open(0).status == WEIRD_NOT_INITIALIZED);
    assert(weird_usbpd_status(1).status == WEIRD_NOT_INITIALIZED);
    assert(weird_usb_hid_open().status == WEIRD_NOT_INITIALIZED);
    assert(weird_test_install() == WEIRD_OK);
    assert(weird_test_install() == WEIRD_BUSY);
    assert(weird_display_count().value == 2 && weird_touch_count().value == 2);
    WeirdResult display = weird_display_open(0), other = weird_display_open(1);
    WeirdResult touch = weird_touch_open(0);
    assert(display.status == WEIRD_OK && other.status == WEIRD_OK && touch.status == WEIRD_OK);
    assert(weird_display_open(0).status == WEIRD_BUSY);
    assert(weird_display_open(2).status == WEIRD_NOT_SUPPORTED);
    assert(weird_touch_open(2).status == WEIRD_NOT_SUPPORTED);
    assert(weird_touch_poll(display.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_display_info(touch.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_display_info(display.value).width == 4);
    assert(weird_display_info(other.value).width == 8);
    assert(weird_display_present(display.value) == WEIRD_OK);
    assert(weird_display_fill_rect(display.value, 0, 0, 1, 1, 65536) == WEIRD_INVALID_ARGUMENT);
    assert(weird_display_fill_rect(display.value, 0, 0, 1, 1, 31) == WEIRD_OK);
    assert(weird_close(display.value) == WEIRD_OK);
    assert(weird_display_info(display.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_display_present(other.value) == WEIRD_OK);
    assert(weird_touch_poll(touch.value).count == 1);
    assert(weird_touch_poll(touch.value).status == WEIRD_WOULD_BLOCK);
    WeirdTouchReport release = weird_touch_poll(touch.value);
    assert(release.status == WEIRD_OK && release.count == 0);
    WeirdResult reopened = weird_display_open(0);
    assert(reopened.status == WEIRD_OK && reopened.value != display.value);
    assert(weird_release_all() == WEIRD_OK);
    assert(weird_display_info(reopened.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_touch_poll(touch.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_gpio_open(0, WEIRD_OUTPUT, 0).status == WEIRD_BUSY);
    assert(weird_gpio_open(2, 99, 0).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_gpio_open(2, WEIRD_OUTPUT, 2).status == WEIRD_INVALID_ARGUMENT);
    WeirdResult pin = weird_gpio_open(2, WEIRD_OUTPUT, 0);
    assert(pin.status == WEIRD_OK && pin.value != 0);
    assert(weird_gpio_open(2, WEIRD_INPUT, 0).status == WEIRD_BUSY);
    assert(weird_gpio_write(pin.value, 1) == WEIRD_OK);
    assert(weird_gpio_read(pin.value).value == 1);
    assert(weird_console_flush(pin.value) == WEIRD_INVALID_HANDLE);
    assert(weird_close(pin.value) == WEIRD_OK);
    assert(weird_gpio_read(pin.value).status == WEIRD_INVALID_HANDLE);
    WeirdResult input = weird_gpio_open(2, WEIRD_INPUT_PULL_UP, 0);
    assert(input.status == WEIRD_OK && input.value != pin.value);
    assert(weird_gpio_read(input.value).value == 1);
    assert(weird_gpio_write(input.value, 0) == WEIRD_INVALID_ARGUMENT);
    assert(weird_close(pin.value) == WEIRD_INVALID_HANDLE);
    assert(weird_close(input.value) == WEIRD_OK);

    assert(weird_i2c_open(0, 8, 9, 1000000).status == WEIRD_NOT_SUPPORTED);
    assert(weird_i2c_open(1, 2, 3, 100000).status == WEIRD_BUSY);
    WeirdResult bus = weird_i2c_open(0, 8, 9, 100000);
    assert(bus.status == WEIRD_OK);
    assert(weird_gpio_open(8, WEIRD_OUTPUT, 0).status == WEIRD_BUSY);
    uint8_t register_address = 0x20, response[3] = {0};
    assert(weird_i2c_segment(bus.value, 0x50, &register_address, 1, response, 3, 1) == WEIRD_OK);
    assert(response[0] == 0x20 && response[2] == 0x22);
    assert(weird_i2c_segment(bus.value, 0x50, response, 3, response, 3, 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_segment(bus.value, 128, NULL, 0, response, 1, 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_segment(bus.value, 0x50, NULL, 1, response, 1, 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_segment(bus.value, 0x50, NULL, 0, NULL, 0, 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_segment(bus.value, 0x51, NULL, 0, response, 1, 1) == WEIRD_ADDRESS_NACK);
    assert(weird_i2c_segment(bus.value, 0x50, NULL, 0, response, 1, 2) == WEIRD_INVALID_ARGUMENT);
    assert(weird_close(bus.value) == WEIRD_OK);
    assert(weird_i2c_segment(bus.value, 0x50, NULL, 0, response, 1, 1) == WEIRD_INVALID_HANDLE);
    assert(weird_i2c_target_open(0, 8, 9, 0x07, target_receive, target_request, 42).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_target_open(0, 8, 9, 0x78, target_receive, target_request, 42).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_i2c_target_open(1, 2, 3, 0x42, target_receive, target_request, 42).status == WEIRD_BUSY);
    WeirdResult target = weird_i2c_target_open(0, 8, 9, 0x42, target_receive, target_request, 42);
    assert(target.status == WEIRD_OK);
    assert(weird_i2c_open(0, 8, 9, 100000).status == WEIRD_BUSY);
    assert(weird_i2c_probe(target.value, 0x50) == WEIRD_INVALID_HANDLE);
    const uint8_t written[2] = {0x10, 0x11};
    uint8_t reply[3] = {0};
    assert(weird_test_i2c_target(written, 2, reply, 3) == 2);
    assert(target_received_len == 2 && target_received[1] == 0x11);
    assert(reply[0] == 0x5a && reply[1] == 0xa5);
    assert(weird_close(target.value) == WEIRD_OK);
    assert(weird_test_i2c_target(written, 1, reply, 3) == 0 && target_received_len == 2);
    target = weird_i2c_target_open(0, 8, 9, 0x42, NULL, NULL, 0);
    assert(target.status == WEIRD_OK && weird_test_i2c_target(written, 1, reply, 3) == 0);
    assert(weird_close(target.value) == WEIRD_OK);
    assert(weird_soft_spi_open(10, 11, 12, 0, 0, 0).status == WEIRD_INVALID_ARGUMENT);
    WeirdResult spi = weird_soft_spi_open(10, 11, 12, 100000, 0, 0);
    assert(spi.status == WEIRD_OK);
    assert(weird_gpio_open(10, WEIRD_OUTPUT, 0).status == WEIRD_BUSY);
    assert(weird_spi_transfer(spi.value, response, response, 3, 0).status == WEIRD_OK);
    assert(weird_spi_transfer(spi.value, response, response + 1, 2, 0).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_spi_transfer(spi.value, NULL, response, 3, 0xa5).status == WEIRD_OK);
    assert(response[0] == 0xa5 && response[2] == 0xa5);
    assert(weird_close(spi.value) == WEIRD_OK);
    assert(weird_spi_transfer(spi.value, NULL, response, 1, 0).status == WEIRD_INVALID_HANDLE);

    assert(weird_uart_open(0, 0, 1, 115200).status == WEIRD_BUSY);
    assert(weird_uart_open(1, 2, 3, 0).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_uart_open(1, 4, 5, 115200).status == WEIRD_INVALID_ARGUMENT);
    WeirdResult serial = weird_uart_open(1, 2, 3, 115200);
    assert(serial.status == WEIRD_OK);
    assert(weird_uart_open(1, 2, 3, 115200).status == WEIRD_BUSY);
    assert(weird_gpio_open(2, WEIRD_OUTPUT, 0).status == WEIRD_BUSY);
    assert(weird_console_flush(serial.value) == WEIRD_INVALID_HANDLE);
    uint8_t serial_data[12] = {1, 2, 3, 4, 5, 6, 7, 8, 9};
    WeirdResult serial_write = weird_uart_write(serial.value, serial_data, 9);
    assert(serial_write.status == WEIRD_WOULD_BLOCK && serial_write.value == 8);
    assert(weird_uart_read(serial.value, serial_data, 12).value == 8);
    assert(weird_uart_flush(serial.value) == WEIRD_OK);
    assert(weird_close(serial.value) == WEIRD_OK);
    assert(weird_uart_flush(serial.value) == WEIRD_INVALID_HANDLE);
    serial = weird_uart_open(1, 2, 3, 115200);
    assert(serial.status == WEIRD_OK);
    assert(weird_release_all() == WEIRD_OK);
    pin = weird_gpio_open(2, WEIRD_OUTPUT, 0);
    assert(pin.status == WEIRD_OK);
    assert(weird_close(pin.value) == WEIRD_OK);

    WeirdResult uart = weird_console_open();
    assert(uart.status == WEIRD_OK);
    assert(weird_uart_flush(uart.value) == WEIRD_INVALID_HANDLE);
    assert(weird_console_open().status == WEIRD_BUSY);
    assert(weird_gpio_read(uart.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_console_write(uart.value, NULL, 0).status == WEIRD_OK);
    assert(weird_console_read(uart.value, NULL, 0).status == WEIRD_OK);
    assert(weird_console_write(uart.value, NULL, 1).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_console_read(uart.value, NULL, 1).status == WEIRD_INVALID_ARGUMENT);
    uint8_t bytes[12] = {0};
    assert(weird_console_read(uart.value, bytes, 12).status == WEIRD_WOULD_BLOCK);
    const uint8_t message[] = "hello world";
    assert(weird_console_write(uart.value, message, WEIRD_MAX_TRANSFER + 1).status == WEIRD_INVALID_ARGUMENT);
    WeirdResult wrote = weird_console_write(uart.value, message, 11);
    assert(wrote.status == WEIRD_WOULD_BLOCK && wrote.value == 8);
    assert(weird_console_flush(uart.value) == WEIRD_WOULD_BLOCK);
    WeirdResult read = weird_console_read(uart.value, bytes, 12);
    assert(read.status == WEIRD_OK && read.value == 8 && memcmp(bytes, message, 8) == 0);
    assert(weird_console_flush(uart.value) == WEIRD_OK);
    assert(weird_console_write(uart.value, message + 8, 3).status == WEIRD_OK);
    assert(weird_console_read(uart.value, bytes + 8, 4).value == 3);
    assert(memcmp(bytes, message, 11) == 0);
    const uint8_t damaged[] = {1, 2, 0xff, 3};
    assert(weird_console_write(uart.value, damaged, 4).status == WEIRD_OK);
    read = weird_console_read(uart.value, bytes, 12);
    assert(read.status == WEIRD_IO && read.value == 2);
    assert(bytes[0] == 1 && bytes[1] == 2);
    read = weird_console_read(uart.value, bytes, 12);
    assert(read.status == WEIRD_OK && read.value == 1 && bytes[0] == 3);
    WeirdTime before = weird_time_now();
    assert(before.status == WEIRD_OK && before.reserved == 0);
    assert(weird_delay_us(123) == WEIRD_OK);
    assert(weird_time_now().micros == before.micros + 123);
    assert(weird_release_all() == WEIRD_OK);
    assert(weird_console_flush(uart.value) == WEIRD_INVALID_HANDLE);
    assert(weird_gpio_open(0, WEIRD_INPUT, 0).status == WEIRD_BUSY);
    assert(weird_console_open().status == WEIRD_OK);
    assert(weird_release_all() == WEIRD_OK);

    // PIOC: the host fixture runs programs in the simulator. This one echoes
    // each mailbox byte plus one: WAITB WB_DATA_MW_SR_1; MOV SFR_CTRL_WR, A;
    // ADDL 1; MOVA SFR_CTRL_RD; JMP 1.
    static const uint16_t echo[] = {0x0000, 0x0014, 0x021e, 0x2c01, 0x101d, 0x6001};
    WeirdResult pioc = weird_pioc_open();
    assert(pioc.status == WEIRD_OK);
    assert(weird_pioc_open().status == WEIRD_BUSY);
    assert(weird_pioc_load(pioc.value, echo, WEIRD_PIOC_WORDS + 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_pioc_load(pioc.value, echo, 6) == WEIRD_OK);
    assert(weird_pioc_receive(pioc.value).status == WEIRD_WOULD_BLOCK);
    assert(weird_pioc_start(pioc.value) == WEIRD_OK);
    assert(weird_pioc_write_sram(pioc.value, 100, echo, 1) == WEIRD_BUSY);
    assert(weird_pioc_send(pioc.value, 256) == WEIRD_INVALID_ARGUMENT);
    assert(weird_pioc_send(pioc.value, 41) == WEIRD_OK);
    WeirdResult echoed = weird_pioc_receive(pioc.value);
    assert(echoed.status == WEIRD_OK && echoed.value == 42);
    assert((weird_pioc_status(pioc.value).value & 0xf) == 0x8);
    const uint8_t shared[] = {7, 8};
    uint8_t back[2] = {0};
    assert(weird_pioc_write_data(pioc.value, 30, shared, 2) == WEIRD_OK);
    assert(weird_pioc_write_data(pioc.value, 31, shared, 2) == WEIRD_INVALID_ARGUMENT);
    assert(weird_pioc_read_data(pioc.value, 30, back, 2) == WEIRD_OK && back[0] == 7 && back[1] == 8);
    const uint8_t grb[] = {0x10, 0x20, 0x30, 0x40, 0x50, 0x60};
    assert(weird_pioc_neopixel_show(pioc.value, grb, 6) == WEIRD_OK);
    assert(weird_pioc_neopixel_show(pioc.value, NULL, 1) == WEIRD_INVALID_ARGUMENT);
    assert(weird_gpio_read(pioc.value).status == WEIRD_INVALID_HANDLE);
    assert(weird_close(pioc.value) == WEIRD_OK);
    assert(weird_pioc_start(pioc.value) == WEIRD_INVALID_HANDLE);
    pioc = weird_pioc_open();
    assert(pioc.status == WEIRD_OK);
    assert(weird_release_all() == WEIRD_OK);

    uint32_t handles[16];
    for (uint32_t i = 0; i < 16; ++i) {
        WeirdResult r = weird_gpio_open(i + 2, WEIRD_OUTPUT, 0);
        assert(r.status == WEIRD_OK);
        handles[i] = r.value;
    }
    assert(weird_gpio_open(31, WEIRD_OUTPUT, 0).status == WEIRD_CAPACITY);
    assert(weird_release_all() == WEIRD_OK);
    for (uint32_t i = 0; i < 16; ++i) assert(weird_gpio_read(handles[i]).status == WEIRD_INVALID_HANDLE);
    assert(weird_gpio_open(31, WEIRD_OUTPUT, 0).status == WEIRD_OK);

    assert(weird_release_all() == WEIRD_OK);
    assert(weird_power_sleep() == WEIRD_OK);
    assert(weird_power_deep_sleep(2, 10, 0, 0).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_power_deep_sleep(WEIRD_POWER_STOP, 10, 0, 2).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_power_deep_sleep(WEIRD_POWER_STOP, 0, 0, 0).status == WEIRD_INVALID_ARGUMENT);
    WeirdResult timed = weird_power_deep_sleep(WEIRD_POWER_STANDBY, 10, 0, 0);
    assert(timed.status == WEIRD_OK && timed.value == WEIRD_WAKE_TIMER);
    WeirdResult wake = weird_gpio_open(3, WEIRD_INPUT_PULL_UP, 0);
    WeirdResult drive = weird_gpio_open(4, WEIRD_OUTPUT, 0);
    WeirdResult woke = weird_power_deep_sleep(WEIRD_POWER_STOP, 0, wake.value, 0);
    assert(woke.status == WEIRD_OK && woke.value == WEIRD_WAKE_PIN);
    assert(weird_power_deep_sleep(WEIRD_POWER_STOP, 0, drive.value, 0).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_close(wake.value) == WEIRD_OK);
    assert(weird_power_deep_sleep(WEIRD_POWER_STOP, 0, wake.value, 0).status == WEIRD_INVALID_HANDLE);
    assert(weird_power_vdd_below(3300).status == WEIRD_INVALID_ARGUMENT);
    assert(weird_power_vdd_below(3000).value == 0 && weird_power_vdd_below(4000).value == 1);
    return 0;
}
