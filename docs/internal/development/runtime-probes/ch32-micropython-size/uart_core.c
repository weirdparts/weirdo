#include "py/mpconfig.h"
#include "py/mphal.h"
// Stub console: a fake memory-mapped register keeps the I/O from folding away.
#define FAKE_UART (*(volatile uint32_t *)0x40000000)
int mp_hal_stdin_rx_chr(void) { return (int)(FAKE_UART & 0xff); }
mp_uint_t mp_hal_stdout_tx_strn(const char *str, mp_uint_t len) {
    for (mp_uint_t i = 0; i < len; i++) FAKE_UART = (uint8_t)str[i];
    return len;
}
