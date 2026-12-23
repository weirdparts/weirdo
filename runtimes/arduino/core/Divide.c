// Unsigned 64-bit division for the CH32 runtime. It replaces the generic
// (weak) compiler_builtins routine, about 1 KB, with RV32M word divisions:
// time reads divide the SysTick count by its ticks-per-microsecond on every
// micros(), millis() and delay. Results are exact for all operands.
#if defined(WEIRD_CH32) || defined(WEIRD_DIVIDE_TEST)
#include <stdint.h>
#ifndef WEIRD_UDIVDI3
#define WEIRD_UDIVDI3 __udivdi3
#endif

uint64_t WEIRD_UDIVDI3(uint64_t n, uint64_t d) {
    if (d >> 32 == 0 && (uint32_t)d <= 0xffff && d) {
        // A 16-bit divisor: each step's dividend, remainder:next half-word,
        // fits a word, so three word divisions give the exact quotient.
        uint32_t v = (uint32_t)d, high = (uint32_t)(n >> 32), low = (uint32_t)n;
        uint32_t qh = high / v, r = high % v;
        uint32_t t = r << 16 | low >> 16;
        uint32_t q1 = t / v;
        t = (t % v) << 16 | (low & 0xffff);
        return (uint64_t)qh << 32 | (uint64_t)q1 << 16 | t / v;
    }
    if (d == 0)
        return UINT64_MAX; // as RISC-V divu; C leaves it undefined
    // Restoring shift-subtract division for wider divisors: the quotient
    // bits shift into n as its dividend bits shift out into r.
    uint64_t r = 0;
    for (int i = 0; i < 64; ++i) {
        r = r << 1 | n >> 63;
        n <<= 1;
        if (r >= d) {
            r -= d;
            n |= 1;
        }
    }
    return n;
}
#endif
