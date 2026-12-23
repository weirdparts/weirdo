//! AG32 ELF validation and packaging shared by the CLI and browser.
use anyhow::{Context, Result, ensure};
use object::{
    LittleEndian, Object, ObjectSymbol, elf,
    read::elf::{FileHeader, ProgramHeader},
};
use weird_board_config::{
    Resolved,
    ag32::{
        DIAGNOSTIC_ADDRESS, FABRIC_STAGE, SRAM_START, application_size, application_start,
        data_start, flash_data_start, in_flash, is_chip, stack_top,
    },
    fabric::IMAGE_BYTES,
};

/// Validate the board identity, entry point and load addresses for this boot layout.
/// Flash and SRAM images use different memory budgets and data placement.
pub fn image(r: &Resolved, input: &[u8]) -> Result<Vec<u8>> {
    r.validate()?;
    ensure!(is_chip(&r.board.chip), "not an AG32 board");
    if in_flash(&r.boot) {
        return flash_image(r, input);
    }
    let h = elf::FileHeader32::<LittleEndian>::parse(input)
        .context("AG32 requires a checked ELF, not a raw binary")?;
    let e = h.endian()?;
    ensure!(
        h.e_type(e) == elf::ET_EXEC
            && h.e_machine(e) == elf::EM_RISCV
            && h.e_entry(e) == SRAM_START
            && h.e_flags(e).0 & !1 == 0,
        "expected a soft-float RISC-V ELF32 with entry at {SRAM_START:#x}"
    );
    let stack_bottom = stack_top(&r.boot) - r.memory.stack_size;
    let mut loads = Vec::new();
    let mut memory = Vec::new();
    let mut entry_executable = false;
    for p in h.program_headers(e, input)? {
        if p.p_type(e) != elf::PT_LOAD || p.p_memsz(e) == 0 {
            continue;
        }
        let v = p.p_vaddr(e);
        let size = p.p_filesz(e);
        let end = v
            .checked_add(p.p_memsz(e))
            .context("ELF address overflow")?;
        let load_end = v.checked_add(size).context("ELF load overflow")?;
        ensure!(size <= p.p_memsz(e), "ELF file data exceeds segment memory");
        ensure!(
            v >= SRAM_START && end <= stack_bottom,
            "ELF segment {v:#x}..{end:#x} exceeds the AG32 SRAM/stack budget"
        );
        ensure!(
            size == 0
                || load_end <= DIAGNOSTIC_ADDRESS
                || (v >= flash_data_start() && load_end <= FABRIC_STAGE),
            "ELF load data {v:#x}..{load_end:#x} overlaps the AG32 diagnostic mailbox or the staged fabric"
        );
        ensure!(
            p.p_paddr(e) == v,
            "AG32 execute and load addresses must match"
        );
        if v == SRAM_START && p.p_flags(e).0 & elf::PF_X.0 != 0 {
            entry_executable = true;
        }
        memory.push((v, end));
        if size != 0 {
            loads.push((
                v,
                p.data(e, input)
                    .map_err(|()| anyhow::anyhow!("truncated ELF segment"))?,
            ));
        }
    }
    ensure!(entry_executable, "missing executable AG32 SRAM entry");
    memory.sort_unstable();
    ensure!(
        memory.windows(2).all(|w| w[0].1 <= w[1].0),
        "overlapping ELF memory segments"
    );
    loads.sort_by_key(|p| p.0);
    let mut bytes = Vec::new();
    let mut previous = SRAM_START;
    for (v, data) in loads {
        ensure!(v >= previous, "overlapping AG32 SRAM load segments");
        bytes.resize((v - SRAM_START) as usize, 0xff);
        bytes.extend_from_slice(data);
        previous = v + data.len() as u32;
    }
    ensure!(!bytes.is_empty(), "AG32 image has no load data");
    r.verify_identity(&bytes)?;
    let file = object::read::elf::ElfFile32::<LittleEndian>::parse(input)?;
    for name in ["_start", "main", "ag32_trap"] {
        ensure!(
            file.symbols().any(|s| {
                s.name() == Ok(name)
                    && !s.is_undefined()
                    && s.section_index().is_some()
                    && s.address() >= u64::from(SRAM_START)
                    && s.address() < u64::from(DIAGNOSTIC_ADDRESS)
            }),
            "AG32 image is missing executable {name}; keep the supplied runtime and entry macro"
        );
    }
    Ok(bytes)
}

/// Convert a checked AG32 ELF to the bytes written at the start of flash.
///
/// Code and constants run in place below the fabric image; initialised data
/// is stored after them and lives in SRAM above the diagnostic mailbox.
fn flash_image(r: &Resolved, input: &[u8]) -> Result<Vec<u8>> {
    let start = application_start(r);
    let h = elf::FileHeader32::<LittleEndian>::parse(input)
        .context("AG32 requires a checked ELF, not a raw binary")?;
    let e = h.endian()?;
    ensure!(
        h.e_type(e) == elf::ET_EXEC
            && h.e_machine(e) == elf::EM_RISCV
            && h.e_entry(e) == start
            && h.e_flags(e).0 & !1 == 0,
        "expected a soft-float RISC-V ELF32 with entry at {start:#x}"
    );
    use weird_board_config::ag32::{BOOT_USB_PACKED, USB_FABRIC};
    let limit = start + application_size(r);
    let packed = r.boot == BOOT_USB_PACKED;
    // Never permit a segment to span the loader's separate commit record.
    let in_slot = |addr: u32, end: u32| {
        (addr >= start && end <= limit)
            || (packed && addr >= USB_FABRIC && end <= USB_FABRIC + IMAGE_BYTES)
    };
    let stack_bottom = stack_top(&r.boot) - r.memory.stack_size;
    let mut loads = Vec::new();
    let mut entry_executable = false;
    for p in h.program_headers(e, input)? {
        if p.p_type(e) != elf::PT_LOAD || p.p_memsz(e) == 0 {
            continue;
        }
        let (v, load, size) = (p.p_vaddr(e), p.p_paddr(e), p.p_filesz(e));
        let end = v
            .checked_add(p.p_memsz(e))
            .context("ELF address overflow")?;
        ensure!(size <= p.p_memsz(e), "ELF file data exceeds segment memory");
        let in_flash = in_slot(v, end);
        ensure!(
            in_flash || (v >= data_start(r) && end <= stack_bottom),
            "ELF segment {v:#x}..{end:#x} is outside the program's flash ({start:#x}..{limit:#x}) and its SRAM"
        );
        ensure!(
            !in_flash || (load == v && size == p.p_memsz(e)),
            "AG32 flash segments must load where they run"
        );
        if size != 0 {
            ensure!(
                load.checked_add(size).is_some_and(|end| in_slot(load, end)),
                "ELF load data {load:#x} +{size} is outside the program's flash; the limit is {limit:#x}"
            );
            loads.push((
                load,
                p.data(e, input)
                    .map_err(|()| anyhow::anyhow!("truncated ELF segment"))?,
            ));
        }
        if v == start && p.p_flags(e).0 & elf::PF_X.0 != 0 {
            entry_executable = true;
        }
    }
    ensure!(entry_executable, "missing executable AG32 flash entry");
    loads.sort_by_key(|p| p.0);
    let mut bytes = Vec::new();
    let mut previous = start;
    for (load, data) in loads {
        ensure!(load >= previous, "overlapping AG32 flash load segments");
        bytes.resize((load - start) as usize, 0xff);
        bytes.extend_from_slice(data);
        previous = load + data.len() as u32;
    }
    if packed {
        ensure!(previous > USB_FABRIC, "missing MicroPython code segment");
        bytes.resize((USB_FABRIC + IMAGE_BYTES - start) as usize, 0xff);
        packed_slots(&bytes)?;
    }
    r.verify_identity(&bytes)?;
    let file = object::read::elf::ElfFile32::<LittleEndian>::parse(input)?;
    let mut required = vec!["_start", "main", "ag32_trap"];
    if r.boot == weird_board_config::ag32::BOOT_LOADER {
        required.push("diretta_usb_loader_v1");
    }
    for name in required {
        ensure!(
            file.symbols().any(|s| {
                s.name() == Ok(name)
                    && !s.is_undefined()
                    && s.section_index().is_some()
                    && u32::try_from(s.address()).is_ok_and(|a| in_slot(a, a.saturating_add(1)))
            }),
            "AG32 image is missing executable {name}; keep the supplied runtime and entry macro"
        );
    }
    Ok(bytes)
}

/// Split the flat ELF representation at the two loader slots. The sector
/// between them is owned exclusively by the loader, never transmitted.
pub fn packed_slots(bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    use weird_board_config::ag32::{USB_APP, USB_FABRIC, USB_RECORD};
    let first = (USB_RECORD - USB_APP) as usize;
    let second = (USB_FABRIC - USB_APP) as usize;
    ensure!(
        bytes.len() == second + IMAGE_BYTES as usize
            && bytes[first..second].iter().all(|&v| v == 0xff),
        "invalid packed Diretta layout"
    );
    Ok((&bytes[..first], &bytes[second..]))
}
