//! Pure ELF validation shared by the CLI and browser compiler.
use anyhow::{Context, Result, ensure};
use object::{
    LittleEndian, Object, ObjectSection, ObjectSymbol, elf,
    read::elf::{FileHeader, ProgramHeader},
};
use weird_board_config::{
    Resolved,
    ch32::{self, FLASH_START, RAM_START},
};

/// Validate load addresses, RAM/stack use and board identity before USB access.
/// Accept ELF only: a flat binary cannot describe its runtime RAM requirements.
/// Whether the program starts the USB console, which takes the request for the
/// loader. Every program has the interrupt and the recovery code, because the
/// crash handler uses them. Only `Console::start` links the USB buffers.
pub fn starts_usb(input: &[u8]) -> Result<bool> {
    let file = object::read::elf::ElfFile32::<LittleEndian>::parse(input)?;
    Ok(file.symbols().any(|symbol| {
        symbol
            .name()
            .is_ok_and(|name| name.contains("weird_hal_wch3usb3DMA"))
    }))
}

pub fn image(r: &Resolved, input: &[u8]) -> Result<Vec<u8>> {
    r.validate()?;
    let capacity = r
        .flash
        .as_ref()
        .context("missing application partition")?
        .application
        .size;
    let h = elf::FileHeader32::<LittleEndian>::parse(input)
        .context("CH32 flashing requires a checked ELF, not a raw binary or D121 AIC")?;
    let e = h.endian()?;
    ensure!(
        h.e_type(e) == elf::ET_EXEC
            && h.e_machine(e) == elf::EM_RISCV
            && h.e_entry(e) == FLASH_START
            && h.e_flags(e).0 & !1 == 0,
        "expected soft-float RISC-V ELF32 with CH32 flash vectors at {FLASH_START:#x}"
    );
    let mut loads = Vec::new();
    let mut memory = Vec::new();
    let mut entry = false;
    for p in h.program_headers(e, input)? {
        if p.p_type(e) != elf::PT_LOAD || p.p_memsz(e) == 0 {
            continue;
        }
        let v = p.p_vaddr(e);
        let size = p.p_filesz(e);
        let end = v
            .checked_add(p.p_memsz(e))
            .context("ELF address overflow")?;
        ensure!(size <= p.p_memsz(e), "ELF file data exceeds segment memory");
        let in_flash = end <= capacity;
        let in_ram =
            v >= RAM_START && end <= RAM_START + ch32::ram_size(&r.board) - r.memory.stack_size;
        ensure!(
            in_flash || in_ram,
            "ELF segment exceeds application flash or static RAM/stack budget"
        );
        memory.push((v, end));
        if size == 0 {
            continue;
        }
        let a = p.p_paddr(e);
        let end = a.checked_add(size).context("ELF load address overflow")?;
        ensure!(end <= capacity, "ELF load data crosses reserved flash");
        ensure!(
            !in_flash || a == v,
            "CH32 flash execute/load addresses differ"
        );
        if v == FLASH_START && p.p_flags(e).0 & elf::PF_X.0 != 0 {
            entry = true;
        }
        loads.push((
            a,
            end,
            p.data(e, input)
                .map_err(|()| anyhow::anyhow!("truncated ELF segment"))?,
        ));
    }
    ensure!(entry, "missing executable CH32 reset vector");
    memory.sort_unstable();
    ensure!(
        memory.windows(2).all(|w| w[0].1 <= w[1].0),
        "overlapping ELF memory segments"
    );
    loads.sort_by_key(|p| p.0);
    let mut bytes = Vec::new();
    let mut previous = FLASH_START;
    for (a, end, data) in loads {
        ensure!(a >= previous, "overlapping flash load segments");
        bytes.resize((a - FLASH_START) as usize, 0xff);
        bytes.extend_from_slice(data);
        previous = end;
    }
    r.verify_identity(&bytes)?;
    if r.board.usb.is_some() {
        let file = object::read::elf::ElfFile32::<LittleEndian>::parse(input)?;
        for name in ["USBFS", "__qingke_rt_USBFS", "__weird_ch32_usb_recovery"] {
            ensure!(
                file.symbols().any(|s| s.name() == Ok(name)
                    && !s.is_undefined()
                    && !s.is_weak()
                    && s.section_index()
                        .and_then(|i| file.section_by_index(i).ok())
                        .is_some_and(|section| section.kind() == object::SectionKind::Text)
                    && s.address() > 0
                    && s.address() < u64::from(capacity)),
                "USB board image is missing {name}; keep the USB console/recovery implementation and ELF symbols"
            );
        }
    }
    Ok(bytes)
}
