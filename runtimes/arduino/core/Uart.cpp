#include "Arduino.h"
#ifdef WEIRD_DIRETTA
WeirdUartSerial Serial0(0), Serial1(1), Serial2(2), Serial3(3), Serial4(4);

void WeirdUartSerial::begin(unsigned long baud) {
    begin(baud, SERIAL_8N1);
}
void WeirdUartSerial::begin(unsigned long baud, uint16_t config) {
    end();
    if (config != SERIAL_8N1) {
        weirdSetLastError(WEIRD_NOT_SUPPORTED);
        return;
    }
    auto opened = weird_uart_open(index, WEIRD_PIN_ANY, WEIRD_PIN_ANY, baud);
    handle = opened.value;
    weirdSetLastError(opened.status);
}
void WeirdUartSerial::end() {
    if (handle) {
        flush();
        weirdSetLastError(weird_close(handle));
        handle = 0;
    }
    pending = -1;
}
int WeirdUartSerial::peek() {
    uint8_t byte;
    if (pending < 0 && weird_uart_read(handle, &byte, 1).value)
        pending = byte;
    return pending;
}
int WeirdUartSerial::available() {
    return peek() >= 0;
}
int WeirdUartSerial::read() {
    int byte = peek();
    pending = -1;
    return byte;
}
void WeirdUartSerial::flush() {
    while (weird_uart_flush(handle) == WEIRD_WOULD_BLOCK) {
    }
}
size_t WeirdUartSerial::write(uint8_t byte) {
    for (;;) {
        auto result = weird_uart_write(handle, &byte, 1);
        if (result.status != WEIRD_WOULD_BLOCK) {
            weirdSetLastError(result.status);
            return result.value;
        }
    }
}
#endif
