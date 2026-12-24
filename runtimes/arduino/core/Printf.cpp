#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

// snprintf without a C library: %d %i %u %x %X %c %s and %%, with a width, `0`,
// `-` and `l`. Print has its own code for decimals.
extern "C" __attribute__((weak)) int snprintf(char *out, size_t size, const char *format, ...) {
    size_t length = 0;
    auto put = [&](char c) {
        if (length + 1 < size)
            out[length] = c;
        length++;
    };
    va_list args;
    va_start(args, format);
    for (; *format; format++) {
        if (*format != '%') {
            put(*format);
            continue;
        }
        bool zeros = false, left = false;
        for (format++; *format == '0' || *format == '-'; format++)
            (*format == '0' ? zeros : left) = true;
        size_t width = 0;
        for (; *format >= '0' && *format <= '9'; format++)
            width = width * 10 + (*format - '0');
        while (*format == 'l')
            format++;
        char digits[12];
        const char *text = digits;
        size_t count = 0;
        bool negative = false;
        switch (*format) {
        case 's':
            text = va_arg(args, const char *);
            while (text[count])
                count++;
            break;
        case 'c':
            digits[count++] = va_arg(args, int);
            break;
        case 'd':
        case 'i':
        case 'u':
        case 'x':
        case 'X': {
            uint32_t value = va_arg(args, uint32_t);
            uint32_t base = *format == 'x' || *format == 'X' ? 16 : 10;
            negative = (*format == 'd' || *format == 'i') && value >> 31;
            if (negative)
                value = -value;
            char *start = digits + sizeof(digits);
            do {
                uint32_t digit = value % base;
                *--start = digit < 10 ? '0' + digit : digit - 10 + (*format == 'X' ? 'A' : 'a');
                value /= base;
            } while (value);
            text = start;
            count = digits + sizeof(digits) - start;
            break;
        }
        case '\0':
            format--;
            continue;
        default:
            put(*format);
            continue;
        }
        size_t used = count + negative;
        size_t padding = width > used ? width - used : 0;
        if (negative && zeros)
            put('-');
        if (!left)
            for (; padding; padding--)
                put(zeros ? '0' : ' ');
        if (negative && !zeros)
            put('-');
        for (size_t i = 0; i < count; i++)
            put(text[i]);
        for (; padding; padding--)
            put(' ');
    }
    va_end(args);
    if (size)
        out[length < size ? length : size - 1] = '\0';
    return static_cast<int>(length);
}
