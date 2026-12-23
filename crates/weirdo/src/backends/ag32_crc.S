# CRC-32 of a memory range, run from SRAM at 0x20000000. ag32_flash.rs holds
# the assembled words; rebuild with
#   riscv64-unknown-elf-gcc -march=rv32i -mabi=ilp32 -nostdlib -Wl,-Ttext=0x20000000 ag32_crc.S
# Mailbox at 0x20001000: [0] address, [1] length in; [2] CRC, [3] 0xc0de0000 | (length & 0xffff) out.
    .option norvc
    .globl _start
_start:
    lui   t0, 0x20001
    lw    a0, 0(t0)
    lw    a1, 4(t0)
    li    a2, -1
    lui   a3, 0xedb88
    addi  a3, a3, 0x320
    beqz  a1, 4f
1:  lbu   t1, 0(a0)
    xor   a2, a2, t1
    li    t2, 8
2:  andi  t1, a2, 1
    srli  a2, a2, 1
    beqz  t1, 3f
    xor   a2, a2, a3
3:  addi  t2, t2, -1
    bnez  t2, 2b
    addi  a0, a0, 1
    addi  a1, a1, -1
    bnez  a1, 1b
4:  not   a2, a2
    sw    a2, 8(t0)
    lw    a1, 4(t0)
    slli  a1, a1, 16
    srli  a1, a1, 16
    lui   t1, 0xc0de0
    or    a1, a1, t1
    sw    a1, 12(t0)
5:  j     5b
