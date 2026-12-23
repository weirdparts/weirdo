"""Optional CPU check for the Chrome test. Reads a RISC-V ELF from stdin.

Enter at the MicroPython C runtime with initialized memory. Stub console
and polling, stopping at the REPL. This bypasses boot, HAL and USB startup.
"""
from io import BytesIO
import sys

from elftools.elf.elffile import ELFFile
from unicorn import Uc, UC_ARCH_RISCV, UC_MODE_RISCV32, UC_HOOK_CODE
from unicorn.riscv_const import (
    UC_RISCV_REG_A0, UC_RISCV_REG_A1, UC_RISCV_REG_PC, UC_RISCV_REG_RA,
    UC_RISCV_REG_GP, UC_RISCV_REG_SP,
)


def run(image):
    cpu = Uc(UC_ARCH_RISCV, UC_MODE_RISCV32)
    cpu.mem_map(0x80000000, 0x40000)
    cpu.mem_map(0x20000000, 0x40000)
    elf = ELFFile(BytesIO(image))
    for seg in elf.iter_segments():
        if seg.header.p_type == "PT_LOAD":
            cpu.mem_write(seg.header.p_vaddr, seg.data())
    symbols = {s.name: s.entry.st_value for s in elf.get_section_by_name(".symtab").iter_symbols()}
    cpu.reg_write(UC_RISCV_REG_GP, symbols["__global_pointer$"])
    cpu.reg_write(UC_RISCV_REG_SP, symbols["__stack_top"] - 256)
    output = bytearray()

    def stub(machine, pc, size, name):
        if name == "mp_hal_stdout_tx_strn":
            output.extend(machine.mem_read(machine.reg_read(UC_RISCV_REG_A0),
                                           machine.reg_read(UC_RISCV_REG_A1)))
        machine.reg_write(UC_RISCV_REG_A0, 0)
        machine.reg_write(UC_RISCV_REG_A1, int(name == "weird_console_open"))
        machine.reg_write(UC_RISCV_REG_PC, machine.reg_read(UC_RISCV_REG_RA))

    for name in ["weird_console_open", "mp_hal_stdout_tx_strn", "weird_micropython_poll"]:
        addr = symbols[name]
        cpu.hook_add(UC_HOOK_CODE, stub, name, addr, addr)
    repl = symbols["pyexec_friendly_repl"]
    cpu.emu_start(symbols["weird_foreign_main"], repl, timeout=5_000_000, count=10_000_000)
    if cpu.reg_read(UC_RISCV_REG_PC) != repl or output != b"42\r\nhello from python\r\n":
        raise RuntimeError(f"Unexpected MicroPython execution: {output!r}")


if __name__ == "__main__":
    run(sys.stdin.buffer.read())
