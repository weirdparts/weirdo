/* E907 machine-mode entry. No FPU, hardware stack swap, or interrupt nesting. */
.section .text.entry,"ax",@progbits
.global _start
.type _start,@function
.balign 4
_start:
    csrci mstatus, 8
    .if {psram_boot}
    /* Keep the first-stage handoff pointer across runtime/data initialization. */
    mv s1, a0
    .endif
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    /* ROM's UART download can leave DMA receiving into its buffers. Stop it
       before taking SRAM ownership, or it can drain UART RX and overwrite RAM.
       D12x has four DMA channels. Skip MMIO if its bus/reset is disabled. */
    li t0, 0x18020410
    lw t1, 0(t0)
    li t2, 0x3000
    and t3, t1, t2
    bne t3, t2, 8f
    la t2, D121_BOOT_DMA_CHANNELS
    li t3, 0x10000100
    li t4, 4
7:
    lw t5, 0(t3)
    sw t5, 0(t2)
    /* Vendor halt sequence: pause, disable, resume. In particular, do not
       assume SD boot left the same DMA state as a completed UART upload. */
    lw t5, 4(t3)
    ori t5, t5, 1
    sw t5, 4(t3)
    sw zero, 0(t3)
    sw zero, 4(t3)
    addi t3, t3, 0x40
    addi t2, t2, 4
    addi t4, t4, -1
    bnez t4, 7b
    fence iorw, iorw
    li t3, 0x10000030
6:
    lw t4, 0(t3)
    andi t4, t4, 15
    bnez t4, 6b
    li t2, -8193
    and t1, t1, t2
    sw t1, 0(t0)
    fence iorw, iorw
8:
    la sp, __stack_top
    li tp, 0
    /* Enable the documented T-Head instruction and memory-map extensions. */
    li t0, 0x408000
    csrs 0x7c0, t0
    /* Disable automatic push/swap. Shallow WFE wakes with MIE clear, as
       required by Embassy's critical-section-protected WFI sequence. */
    li t0, 0x3000f
    csrc 0x7e1, t0
    csrsi 0x7e1, 20
    la t0, d121_trap_entry
    ori t0, t0, 3
    csrw mtvec, t0
    la t0, d121_vectors
    csrw 0x307, t0
    /* The loader writes initialized data at its execution address in SRAM. */
    la t0, __bss_start
    la t1, __bss_end
1:
    bgeu t0, t1, 2f
    sw zero, 0(t0)
    addi t0, t0, 4
    j 1b
2:
    fence.i
    call d121_board_pre_init
    .if {psram_boot}
    mv a0, s1
    .endif
    call d121_runtime_init
    call main
3:
    j 3b
.size _start, .-_start

/* Persistent board builds override this with their early recovery hook. */
.section .text.board_pre_init,"ax",@progbits
.global d121_default_pre_init
.type d121_default_pre_init,@function
d121_default_pre_init:
    ret
.size d121_default_pre_init, .-d121_default_pre_init

.section .vectors,"a",@progbits
.balign 64
d121_vectors:
.rept 112
    .word d121_trap_entry
.endr

.section .text.trap,"ax",@progbits
.balign 64
.global d121_trap_entry
.type d121_trap_entry,@function
d121_trap_entry:
    /* Save every caller-saved integer register. Callee-saved registers are
       preserved by the Rust C ABI. No code in this image uses the FPU. */
    addi sp, sp, -64
    sw ra, 0(sp)
    sw t0, 4(sp)
    sw t1, 8(sp)
    sw t2, 12(sp)
    sw a0, 16(sp)
    sw a1, 20(sp)
    sw a2, 24(sp)
    sw a3, 28(sp)
    sw a4, 32(sp)
    sw a5, 36(sp)
    sw a6, 40(sp)
    sw a7, 44(sp)
    sw t3, 48(sp)
    sw t4, 52(sp)
    sw t5, 56(sp)
    sw t6, 60(sp)
    csrr a0, mcause
    csrr a1, mepc
    csrr a2, mtval
    call d121_trap
    lw ra, 0(sp)
    lw t0, 4(sp)
    lw t1, 8(sp)
    lw t2, 12(sp)
    lw a0, 16(sp)
    lw a1, 20(sp)
    lw a2, 24(sp)
    lw a3, 28(sp)
    lw a4, 32(sp)
    lw a5, 36(sp)
    lw a6, 40(sp)
    lw a7, 44(sp)
    lw t3, 48(sp)
    lw t4, 52(sp)
    lw t5, 56(sp)
    lw t6, 60(sp)
    addi sp, sp, 64
    mret
.size d121_trap_entry, .-d121_trap_entry
