use anyhow::{Context, Result, ensure};
use object::{
    LittleEndian, Object, ObjectSymbol, elf,
    read::elf::{FileHeader, ProgramHeader},
};
use weird_app_image::{APP_MIN, BASE, CRC, Header, Policy};
use weird_board_config::Resolved;
use weird_chip_config::d121::Part;

pub fn policy(config: &Resolved) -> Result<Policy> {
    config.validate()?;
    ensure!(
        config.boot == "d121-rom-sram" && config.runtime == "none",
        "development loader requires SRAM/no-executor configuration"
    );
    ensure!(
        config.board.psram.regions.is_empty(),
        "named PSRAM reservations need application-layout integration; the development loader cannot honor them yet"
    );
    Ok(Policy {
        part: if config.board.chip == "d121bav" {
            Part::D121Bav
        } else {
            Part::D121Bbv
        },
        board: config.fingerprint()?,
    })
}

pub fn pack(bytes: &[u8], config: &Resolved) -> Result<Vec<u8>> {
    let policy = policy(config)?;
    let header = elf::FileHeader32::<LittleEndian>::parse(bytes)?;
    let endian = header.endian()?;
    ensure!(
        header.e_type(endian) == elf::ET_EXEC
            && header.e_machine(endian) == elf::EM_RISCV
            && header.e_version(endian) == 1
            && header.e_flags(endian).0 & !1 == 0,
        "expected RV32IMAC/ILP32 little-endian executable"
    );
    let file = object::read::elf::ElfFile32::<LittleEndian>::parse(bytes)?;
    let symbol = |name: &str| -> Result<u32> {
        let mut symbols = file
            .symbols()
            .filter(|s| s.name() == Ok(name) && !s.is_undefined());
        let value = symbols
            .next()
            .with_context(|| format!("missing symbol {name}"))?
            .address();
        ensure!(symbols.next().is_none(), "duplicate symbol {name}");
        Ok(value.try_into()?)
    };
    let stack_bottom = symbol("__stack_bottom")?;
    let stack_top = symbol("__stack_top")?;
    let global_pointer = symbol("__global_pointer$")?;
    let mut segments = Vec::new();
    let mut executable_entry = false;
    let mut stack_found = false;
    for segment in header.program_headers(endian, bytes)? {
        let kind = segment.p_type(endian);
        ensure!(
            kind != elf::PT_DYNAMIC && kind != elf::PT_INTERP && kind != elf::PT_TLS,
            "dynamic loading and TLS are unsupported"
        );
        if kind != elf::PT_LOAD || segment.p_memsz(endian) == 0 {
            continue;
        }
        let address = segment.p_vaddr(endian);
        let memory_end = address
            .checked_add(segment.p_memsz(endian))
            .context("ELF address overflow")?;
        let size = segment.p_filesz(endian);
        ensure!(
            segment.p_paddr(endian) == address
                && size <= segment.p_memsz(endian)
                && address >= APP_MIN
                && memory_end <= BASE + policy.part.psram_bytes() as u32,
            "ELF segment exceeds initialized PSRAM"
        );
        if address == stack_bottom && memory_end == stack_top {
            ensure!(
                !stack_found && size == 0 && segment.p_flags(endian) == (elf::PF_R | elf::PF_W),
                "stack must have one separate, zero-file-size RW load segment"
            );
            stack_found = true;
            continue;
        }
        ensure!(memory_end <= stack_bottom, "image overlaps stack");
        if segment.p_flags(endian).0 & elf::PF_X.0 != 0
            && address <= header.e_entry(endian)
            && header.e_entry(endian) < address + size
        {
            executable_entry = true;
        }
        let data = segment
            .data(endian, bytes)
            .map_err(|()| anyhow::anyhow!("truncated ELF segment"))?;
        segments.push((address, memory_end, data));
    }
    ensure!(
        stack_found && executable_entry && !segments.is_empty() && segments.len() <= 16,
        "missing executable entry/stack, or excessive load segments"
    );
    segments.sort_by_key(|s| s.0);
    let load = segments[0].0;
    let mut previous_end = load;
    let mut payload = Vec::new();
    for (address, end, data) in &segments {
        ensure!(*address >= previous_end, "overlapping ELF memory segments");
        previous_end = *end;
        if !data.is_empty() {
            payload.resize((*address - load) as usize, 0);
            payload.extend_from_slice(data);
        }
    }
    config.verify_identity(&payload)?;
    let h = Header {
        part: policy.part,
        board: policy.board,
        load,
        file_size: payload.len().try_into()?,
        memory_size: previous_end - load,
        entry: header.e_entry(endian),
        stack_bottom,
        stack_top,
        global_pointer,
        payload_crc: CRC.checksum(&payload),
    };
    let layout = h
        .validate(policy)
        .map_err(|e| anyhow::anyhow!("application layout: {e:?}"))?;
    layout
        .verify(&payload)
        .map_err(|e| anyhow::anyhow!("application payload: {e:?}"))?;
    let mut image = h.encode().to_vec();
    image.extend_from_slice(&payload);
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn fixture() -> (Resolved, Vec<u8>) {
        let config = Resolved {
            board: weird_board_config::Board::parse(weird_board_config::Q343).unwrap(),
            boot: "d121-rom-sram".into(),
            runtime: "none".into(),
            memory: Default::default(),
            flash: None,
            linker_script: None,
            fabric: None,
        };
        let mut bytes = vec![0; 0x478];
        bytes[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&243u16.to_le_bytes());
        for (at, value) in [(20, 1), (24, APP_MIN), (28, 52), (32, 0x400), (36, 1)] {
            put(&mut bytes, at, value);
        }
        for (at, value) in [(40, 52u16), (42, 32), (44, 2), (46, 40), (48, 3), (50, 2)] {
            bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
        let identity = config.identity().unwrap();
        let size = identity.len() as u32 + 4;
        for (index, value) in [1, 0x100, APP_MIN, APP_MIN, size, size + 64, 5, 4]
            .iter()
            .enumerate()
        {
            put(&mut bytes, 52 + index * 4, *value);
        }
        for (index, value) in [1, 0, APP_MIN + 4096, APP_MIN + 4096, 0, 4096, 6, 16]
            .iter()
            .enumerate()
        {
            put(&mut bytes, 84 + index * 4, *value);
        }
        bytes[0x100..0x104].copy_from_slice(&[0x13, 0, 0, 0]);
        bytes[0x104..0x104 + identity.len()].copy_from_slice(&identity);
        let mut strings = vec![0];
        for (index, (name, value)) in [
            ("__stack_bottom", APP_MIN + 4096),
            ("__stack_top", APP_MIN + 8192),
            ("__global_pointer$", APP_MIN + 2048),
        ]
        .into_iter()
        .enumerate()
        {
            let at = 0x200 + (index + 1) * 16;
            put(&mut bytes, at, strings.len() as u32);
            put(&mut bytes, at + 4, value);
            bytes[at + 12] = 0x10;
            bytes[at + 14..at + 16].copy_from_slice(&0xfff1u16.to_le_bytes());
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }
        bytes[0x300..0x300 + strings.len()].copy_from_slice(&strings);
        for (index, value) in [0, 2, 0, 0, 0x200, 64, 2, 1, 4, 16].iter().enumerate() {
            put(&mut bytes, 0x428 + index * 4, *value);
        }
        for (index, value) in [0, 3, 0, 0, 0x300, strings.len() as u32, 0, 0, 1, 0]
            .iter()
            .enumerate()
        {
            put(&mut bytes, 0x450 + index * 4, *value);
        }
        (config, bytes)
    }
    #[test]
    fn packs_real_elf_structure_and_rejects_truncation() {
        let (config, elf) = fixture();
        let image = pack(&elf, &config).unwrap();
        let layout =
            Header::decode(image[..128].try_into().unwrap(), policy(&config).unwrap()).unwrap();
        layout.verify(&image[128..]).unwrap();
        assert_eq!(layout.header().entry, APP_MIN);
        for end in 0..elf.len() {
            assert!(pack(&elf[..end], &config).is_err(), "truncated at {end}");
        }
    }
    #[test]
    fn rejects_bad_abi_segments_entry_identity_and_stack() {
        let (config, elf) = fixture();
        for (at, value) in [
            (36, 5),
            (24, APP_MIN + 2048),
            (52, elf::PT_DYNAMIC.0),
            (64, APP_MIN + 4),
            (68, u32::MAX),
            (72, 1),
            (76, 4),
            (100, 1),
            (108, 5),
            (92, 0x4000_0000),
            (0x214, APP_MIN + 16),
            (0x234, 0),
        ] {
            let mut bad = elf.clone();
            put(&mut bad, at, value);
            assert!(pack(&bad, &config).is_err(), "offset {at} = {value}");
        }
        let mut bad = elf;
        bad[0x104] ^= 1;
        assert!(pack(&bad, &config).is_err());
    }
}
