// Linked as RV32 ELF for native DWARF tests; never uploaded by the test script.
__attribute__((noinline)) void fault_site(void) { __asm__ volatile("unimp"); }
void _start(void) { fault_site(); for (;;) {} }
