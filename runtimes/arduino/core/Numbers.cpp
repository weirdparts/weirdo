#include <stddef.h>
#include <stdint.h>
#include <limits.h>
#include <math.h>
// Core-required Arduino numeric hooks. Float conversion uses Rust core's
// formatter, exported by the Arduino runtime archive. Parsing uses newlib.
extern "C" char *weird_arduino_dtostrf(double, signed char, unsigned char, char *);
extern "C" char *dtostrf(double value, signed char width, unsigned char precision, char *out) {
    return weird_arduino_dtostrf(value, width, precision, out);
}
extern "C" char *ultoa(unsigned long value, char *out, int radix) {
    if (radix < 2 || radix > 36) {
        out[0] = 0;
        return out;
    }
    char digits[sizeof(value) * CHAR_BIT];
    size_t length = 0;
    do {
        digits[length++] = "0123456789abcdefghijklmnopqrstuvwxyz"[value % radix];
        value /= radix;
    } while (value);
    for (size_t i = 0; i < length; ++i)
        out[i] = digits[length - i - 1];
    out[length] = 0;
    return out;
}
extern "C" char *ltoa(long value, char *out, int radix) {
    if (radix == 10 && value < 0) {
        out[0] = '-';
        ultoa(0UL - static_cast<unsigned long>(value), out + 1, radix);
    } else
        ultoa(static_cast<unsigned long>(value), out, radix);
    return out;
}
extern "C" char *itoa(int value, char *out, int radix) {
    return ltoa(value, out, radix);
}
extern "C" char *utoa(unsigned value, char *out, int radix) {
    return ultoa(value, out, radix);
}
// `isnan` and `isinf` of newlib's math.h, which `Print` uses for a float.
extern "C" int __fpclassifyf(float value) {
    return __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, value);
}
extern "C" int __fpclassifyd(double value) {
    return __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, value);
}
#if defined(__riscv)
// Newlib strtod needs the target's quiet-NaN constructor, not a full libm.
extern "C" double nan(const char *) {
    return __builtin_nan("");
}
#endif
