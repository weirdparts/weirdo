#include "ag32.h"

#define FCB_OK 0x000f0002u
/* The uncompressed fabric image, written to flash by flash.sh. */
#define FABRIC_IMAGE 0x80010000u
#define READY_SPINS 2000000u

static int wait_set(uint32_t mask) {
    for (uint32_t i = 0; i < READY_SPINS; i++) {
        if (AG32_SYSCTL_CLK_CNTL & mask) return 1;
    }
    return 0;
}

int main(void) {
    volatile uint32_t *result = (volatile uint32_t *)0x20001000u;
    result[1] = 0;
    result[2] = 0;
    result[0] = ag32_fcb_config((const uint32_t *)FABRIC_IMAGE, 24986u);
    if (result[0] == FCB_OK) {
        /* ag32_fcb_config leaves SYSCLK on the internal RC oscillator with the
         * crystal and PLL off. The fabric clock follows SYSCLK, so move it to
         * the crystal-fed PLL the fabric image configures. Stay on the RC
         * oscillator if either never reports ready. */
        AG32_SYSCTL_CLK_CNTL |= AG32_CLK_HSE_ON;
        if (wait_set(AG32_CLK_HSE_READY)) {
            AG32_SYSCTL_CLK_CNTL |= AG32_CLK_PLL_ON;
            if (wait_set(AG32_CLK_PLL_READY)) {
                AG32_SYSCTL_CLK_CNTL = (AG32_SYSCTL_CLK_CNTL & ~AG32_CLK_SOURCE_MASK) | AG32_CLK_SOURCE_PLL;
                result[2] = 1;
            } else {
                result[2] = 0xe2;
            }
        } else {
            result[2] = 0xe1;
        }
    }
    result[1] = AG32_SYSCTL_CLK_CNTL;
    for (;;) { }
}
