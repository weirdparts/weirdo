#include "ag32.h"

#define FCB_OK 0x000f0002u
#define READY_SPINS 2000000u
#define SWJ_CNTL AG32_REG32(0x03000014u)
#define GPIO_AFSEL(n) AG32_REG32(AG32_GPIO0_BASE + (uint32_t)(n) * 0x1000u + 0x420u)

/* UART0 is clocked by SYSCLK: the PLL the fabric image sets up (10 MHz, the
 * toolchain's default) or, if that never locks, the internal oscillator. */
#define PLL_HZ 10000000u
#define RC_HZ 14470000u

static int wait_set(uint32_t mask) {
    for (uint32_t i = 0; i < READY_SPINS; i++) {
        if (AG32_SYSCTL_CLK_CNTL & mask) return 1;
    }
    return 0;
}

static void put(const char *text) {
    while (*text) ag32_uart_putc(AG32_UART0, (uint8_t)*text++, 1000000u);
}

int main(void) {
    volatile uint32_t *result = (volatile uint32_t *)0x20001000u;
    result[1] = 0;
    result[2] = 0;
    uint32_t clock = RC_HZ;
    result[0] = ag32_fcb_config((const uint32_t *)0x20002000u, 24986u);
    if (result[0] != FCB_OK) for (;;) { }
    AG32_SYSCTL_CLK_CNTL |= AG32_CLK_HSE_ON;
    if (wait_set(AG32_CLK_HSE_READY)) {
        AG32_SYSCTL_CLK_CNTL |= AG32_CLK_PLL_ON;
        if (wait_set(AG32_CLK_PLL_READY)) {
            AG32_SYSCTL_CLK_CNTL = (AG32_SYSCTL_CLK_CNTL & ~AG32_CLK_SOURCE_MASK) | AG32_CLK_SOURCE_PLL;
            clock = PLL_HZ;
        }
    }
    result[1] = AG32_SYSCTL_CLK_CNTL;

    /* IO26 is a JTAG pin until the debug port is narrowed to SWD. */
    SWJ_CNTL = 0x1cu;
    /* UART0 transmits on GPIO7.6 and receives on GPIO6.1; the fabric image
     * carries those two lanes to the pins. */
    ag32_apb_enable(AG32_APB_GPIO(6));
    ag32_apb_enable(AG32_APB_GPIO(7));
    GPIO_AFSEL(6) |= 1u << 1;
    GPIO_AFSEL(7) |= 1u << 6;
    ag32_uart_init(AG32_UART0, clock, 115200u);

    put("diretta uart0\r\n");
    for (;;) {
        uint8_t value;
        if (ag32_uart_getc(AG32_UART0, &value, 1000000u) == 0) {
            ag32_uart_putc(AG32_UART0, value, 1000000u);
            result[2]++;
        } else {
            ag32_uart_putc(AG32_UART0, 'U', 1000000u);
        }
    }
}
