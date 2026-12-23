"""Run a browser-built Diretta Embassy ELF from stdin on an emulated RV32 CPU.

Start at the board runtime's executor with initialized memory. Keep the
real scheduler, application futures, task ABI and wake path. Replace only
USB, GPIO and clock calls. No loader, startup, ISR or peripheral testing.
"""
from io import BytesIO
import sys

from elftools.elf.elffile import ELFFile
from unicorn import Uc, UC_ARCH_RISCV, UC_MODE_RISCV32, UC_HOOK_CODE
from unicorn.riscv_const import (
    UC_RISCV_REG_A0, UC_RISCV_REG_A1, UC_RISCV_REG_A2, UC_RISCV_REG_PC,
    UC_RISCV_REG_RA, UC_RISCV_REG_GP, UC_RISCV_REG_SP,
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
    entry, = (pc for name, pc in symbols.items() if name.startswith("_ZN3app8executor3run"))
    echoes = []
    levels = []
    deadlines = []
    waiting = set()
    # After waking the real executor, return Pending (false) to the timer.
    # The task must get polled a second time before its delay can finish.
    trampoline = 0x8003f000
    cpu.mem_write(trampoline, bytes.fromhex("1305000067800500"))  # li a0,0; jr a1
    resumes = []

    def resume(machine, pc, size, _):
        machine.reg_write(UC_RISCV_REG_A1, resumes.pop())

    cpu.hook_add(UC_HOOK_CODE, resume, None, trampoline, trampoline)

    def stub(machine, pc, size, name):
        a, b, c = (machine.reg_read(reg) for reg in
                   [UC_RISCV_REG_A0, UC_RISCV_REG_A1, UC_RISCV_REG_A2])
        result = 0
        if name == "browser_usb":
            if a == 1 and not echoes:
                machine.mem_write(b, b"hey")
                result = 3
            elif a == 2:
                echoes.append(bytes(machine.mem_read(b, c)))
                result = c
        elif name == "browser_lights" and a == 1:
            levels.append(b)
        elif name == "browser_deadline":
            deadlines.append(a)
            result = a
            machine.reg_write(UC_RISCV_REG_A1, 0)
        elif name == "browser_timer":
            if c not in waiting:
                # Queue this task again through the actual Embassy waker.
                waiting.add(c)
                resumes.append(machine.reg_read(UC_RISCV_REG_RA))
                machine.reg_write(UC_RISCV_REG_RA, trampoline)
                machine.reg_write(UC_RISCV_REG_A0, c)
                machine.reg_write(UC_RISCV_REG_PC, symbols["browser_wake"])
                return
            waiting.remove(c)
            result = 1
        machine.reg_write(UC_RISCV_REG_A0, result)
        machine.reg_write(UC_RISCV_REG_PC, machine.reg_read(UC_RISCV_REG_RA))
        if echoes and len(levels) >= 2:
            machine.emu_stop()

    for name in ["browser_usb", "browser_lights", "browser_timer", "browser_deadline"]:
        addr = symbols[name]
        cpu.hook_add(UC_HOOK_CODE, stub, name, addr, addr)
    cpu.emu_start(entry, 0, timeout=5_000_000, count=2_000_000)
    if echoes != [b"hey"] or levels != [1, 0] or 500 not in deadlines:
        raise RuntimeError(f"Unexpected Embassy execution: {echoes[:4]} {levels[:4]} {deadlines[:8]}")


if __name__ == "__main__":
    run(sys.stdin.buffer.read())
