// Host check for runtimes/arduino/core/Divide.c, the CH32 Arduino __udivdi3:
// edge cases and random operands against the compiler's own division.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
uint64_t weird_udivdi3_test(uint64_t, uint64_t);
static uint64_t s = 0x9e3779b97f4a7c15u;
static uint64_t rnd(void) { s ^= s << 13; s ^= s >> 7; s ^= s << 17; return s; }
int main(void) {
    static const uint64_t edge[] = {1, 2, 3, 5, 6, 7, 0xff, 0xffff, 0x10000, 0x10001, 0xffffffffu, 0x100000000u, 0x100000001u, UINT64_MAX, UINT64_MAX - 1, 1000000, 48000000u / 8};
    long checks = 0;
    for (unsigned i = 0; i < sizeof edge / sizeof *edge; i++)
        for (unsigned j = 0; j < sizeof edge / sizeof *edge; j++, checks++)
            if (weird_udivdi3_test(edge[i], edge[j]) != edge[i] / edge[j]) { printf("FAIL %llx/%llx\n", (unsigned long long)edge[i], (unsigned long long)edge[j]); return 1; }
    for (long k = 0; k < 20000000; k++, checks++) {
        uint64_t n = rnd() >> (rnd() & 63), d = rnd() >> (rnd() & 63);
        if (k & 1) d &= 0xffff;
        if (!d) d = 1 + (k & 7);
        if (weird_udivdi3_test(n, d) != n / d) { printf("FAIL %llx/%llx\n", (unsigned long long)n, (unsigned long long)d); return 1; }
    }
    printf("udivdi3: %ld checks passed\n", checks);
    return 0;
}
