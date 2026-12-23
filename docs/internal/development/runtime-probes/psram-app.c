// Internal handoff probe. This is linked separately from the SRAM Rust loader.
#include <stdint.h>

typedef struct {
    uint32_t version;
    uint32_t (*callback)(uint32_t);
    uint32_t stack_low;
    uint32_t stack_high;
} Services;
_Static_assert(sizeof(Services) == 16, "service record ABI");

static volatile uint32_t initialized = 0x12345678;
static volatile uint32_t calls;
static const uint32_t constants[] = {0x19283746, 0xabcdef01, 0x76543210};

__attribute__((section(".text.entry")))
uint32_t app_entry(const Services *services) {
    volatile uint32_t local[256];
    if (services->version != 1) return 1;
    if ((uintptr_t)local < services->stack_low ||
        (uintptr_t)(local + 256) > services->stack_high) return 2;
    uint32_t run = calls;
    uint32_t expected = (run & 1) ? (0x12345678 ^ 0xa5a5a5a5) : 0x12345678;
    if (initialized != expected) return 3;
    for (uint32_t i = 0; i < 256; ++i) local[i] = (i * 0x10203041u) ^ run;
    for (uint32_t i = 0; i < 256; ++i) {
        if (local[i] != ((i * 0x10203041u) ^ run)) return 4;
    }
    // Force loads from the separately linked read-only section.
    const volatile uint32_t *rom = constants;
    if (rom[0] != 0x19283746 || rom[1] != 0xabcdef01 || rom[2] != 0x76543210) return 5;
    if (services->callback(run) != (run ^ 0xc001cafe)) return 6;
    initialized ^= 0xa5a5a5a5;
    calls = run + 1;
    return 0x600d0000 | calls;
}
