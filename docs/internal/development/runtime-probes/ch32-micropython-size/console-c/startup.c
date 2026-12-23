/* SIZE PROTOTYPE, NEVER RUN: minimal QingKe V4C startup for CH32X035: vector
   table up to USBFS, .data/.bss init, 48 MHz HCLK, 1 ms SysTick. */
#include <stdint.h>
extern uint32_t _sidata[], _sdata[], _edata[], _sbss[], _ebss[], _stack_top[];
int main(void);
void USBFS_IRQHandler(void);
volatile uint32_t ticks_ms;
__attribute__((interrupt)) void SysTick_Handler(void) {
    *(volatile uint32_t *)0xe000f004u = 0;
    ticks_ms++;
}
__attribute__((interrupt)) static void default_handler(void) { for (;;) {} }
void reset_handler(void);
__attribute__((section(".vectors"), used)) static void (*const vectors[46])(void) = {
    [0] = reset_handler, [2] = default_handler, [3] = default_handler,
    [12] = SysTick_Handler, [45] = USBFS_IRQHandler,
};
__attribute__((naked, section(".reset"))) void reset_handler(void) {
    __asm__ volatile(
        ".option push\n.option norelax\nla gp, __global_pointer$\n.option pop\n"
        "la sp, _stack_top\n"
        "li t0, 0x1f\ncsrw 0xbc0, t0\n"    /* INTSYSCR: nesting + HPE */
        "la t0, vectors\nori t0, t0, 3\ncsrw mtvec, t0\n"
        "li t0, 0x88\ncsrs mstatus, t0\n"
        "j start\n");
}
__attribute__((used)) void start(void) {
    for (uint32_t *s = _sidata, *d = _sdata; d < _edata;) *d++ = *s++;
    for (uint32_t *d = _sbss; d < _ebss;) *d++ = 0;
    *(volatile uint32_t *)0x40021004u &= ~0xf0u; /* HPRE = /1: 48 MHz HSI */
    *(volatile uint32_t *)0xe000f008u = 0;
    *(volatile uint32_t *)0xe000f010u = 48000000 / 8 / 1000 - 1;
    *(volatile uint32_t *)0xe000f000u = 0x0b; /* enable, interrupt, auto-reload, HCLK/8 */
    *(volatile uint32_t *)0xe000e100u = 1u << 12;
    main();
    for (;;) {}
}
