#include <stdint.h>
/* Mailbox at 0x20001000: [0]=addr [1]=len in, [2]=crc32 [3]=done marker out. */
int main(void) {
    volatile uint32_t *m = (volatile uint32_t *)0x20001000u;
    const uint8_t *p = (const uint8_t *)m[0];
    uint32_t n = m[1], c = 0xffffffffu;
    for (uint32_t i = 0; i < n; i++) {
        c ^= p[i];
        for (int k = 0; k < 8; k++) c = (c >> 1) ^ (0xedb88320u & -(c & 1));
    }
    m[2] = ~c;
    m[3] = 0xc0de0000u | (n & 0xffff);
    for (;;) { }
}
