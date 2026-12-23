use anyhow::{Result, bail, ensure};
use md5::{Digest, Md5};
use object::{
    LittleEndian, elf,
    read::elf::{FileHeader, ProgramHeader},
};

pub use weird_board_config::{ENTRY, LOAD};
pub const STACK: u32 = weird_board_config::SRAM_END - 4096;
fn word(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(at..at + 4)
            .ok_or_else(|| anyhow::anyhow!("truncated image"))?
            .try_into()?,
    ))
}
fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn checksum(data: &[u8]) -> u32 {
    !data.chunks_exact(4).fold(0u32, |sum, w| {
        sum.wrapping_add(u32::from_le_bytes(w.try_into().unwrap()))
    })
}

pub fn validate(data: &[u8]) -> Result<()> {
    ensure!(
        data.len() >= 528 && data.len() % 256 == 16 && data.starts_with(b"AIC "),
        "invalid AIC size or magic"
    );
    ensure!(
        data.len() <= (STACK - LOAD) as usize,
        "AIC overlaps reserved stack"
    );
    let length = data.len() as u32;
    ensure!(
        word(data, 8)? == 0x10001 && word(data, 12)? == length && word(data, 16)? == 0,
        "unsupported AIC header"
    );
    ensure!(
        (1..=length - 272).contains(&word(data, 20)?)
            && word(data, 24)? == LOAD
            && word(data, 28)? == ENTRY,
        "AIC payload outside SRAM boot layout"
    );
    ensure!(
        word(data, 32)? == 0
            && word(data, 36)? == 0
            && word(data, 40)? == length - 16
            && word(data, 44)? == 16
            && data[48..256].iter().all(|&b| b == 0),
        "signed/encrypted or unsupported AIC resources"
    );
    ensure!(checksum(data) == 0, "AIC checksum mismatch");
    ensure!(
        Md5::digest(&data[8..data.len() - 16])[..] == data[data.len() - 16..],
        "AIC MD5 mismatch"
    );
    Ok(())
}

pub fn pack(payload: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        !payload.is_empty() && payload.len() <= (STACK - ENTRY) as usize,
        "empty or oversized SRAM payload"
    );
    let padded = payload.len().next_multiple_of(256);
    let length = 256 + padded + 16;
    ensure!(
        length <= (STACK - LOAD) as usize,
        "AIC padding overlaps reserved 4 KiB stack"
    );
    let mut image = vec![0; length];
    image[..4].copy_from_slice(b"AIC ");
    for (offset, value) in [
        (8, 0x10001),
        (12, length as u32),
        (20, payload.len() as u32),
        (24, LOAD),
        (28, ENTRY),
        (40, length as u32 - 16),
        (44, 16),
    ] {
        put(&mut image, offset, value);
    }
    image[256..256 + payload.len()].copy_from_slice(payload);
    let md5 = Md5::digest(&image[8..length - 16]);
    image[length - 16..].copy_from_slice(&md5);
    let sum = checksum(&image);
    put(&mut image, 4, sum);
    validate(&image)?;
    Ok(image)
}

fn elf_payload_with_limit(elf: &[u8], limit: u32) -> Result<Vec<u8>> {
    // `object` decodes ELF structure; this module enforces the D121 ROM layout.
    let header = elf::FileHeader32::<LittleEndian>::parse(elf)?;
    let endian = header.endian()?;
    ensure!(
        header.e_type(endian) == elf::ET_EXEC
            && header.e_machine(endian) == elf::EM_RISCV
            && header.e_version(endian) == 1
            && header.e_entry(endian) == ENTRY
            && usize::from(header.e_phentsize(endian))
                == core::mem::size_of::<elf::ProgramHeader32<LittleEndian>>(),
        "expected little-endian RISC-V ELF32 executable linked at {ENTRY:#x}"
    );
    let mut segments = Vec::new();
    let mut entry_valid = false;
    for segment in header.program_headers(endian, elf)? {
        let virtual_addr = segment.p_vaddr(endian);
        let address = segment.p_paddr(endian);
        let size = segment.p_filesz(endian) as usize;
        let memory = segment.p_memsz(endian);
        if segment.p_type(endian) != elf::PT_LOAD || memory == 0 {
            continue;
        }
        let end = address
            .checked_add(memory)
            .ok_or_else(|| anyhow::anyhow!("ELF address overflow"))?;
        ensure!(
            address == virtual_addr && address >= ENTRY && end <= limit,
            "ELF load segment or BSS outside SRAM budget"
        );
        ensure!(size <= memory as usize, "truncated ELF segment");
        if segment.p_flags(endian).0 & elf::PF_X.0 != 0
            && address <= ENTRY
            && u64::from(ENTRY) < u64::from(address) + size as u64
        {
            entry_valid = true;
        }
        segments.push((
            address,
            end,
            segment
                .data(endian, elf)
                .map_err(|()| anyhow::anyhow!("truncated ELF segment"))?,
        ));
    }
    ensure!(entry_valid, "ELF entry point has no executable bytes");
    segments.sort_by_key(|s| s.0);
    let mut payload = Vec::new();
    let mut previous_end = ENTRY;
    for (address, end, data) in segments {
        ensure!(address >= previous_end, "overlapping ELF memory segments");
        previous_end = end;
        if !data.is_empty() {
            payload.resize((address - ENTRY) as usize, 0);
            payload.extend_from_slice(data);
        }
    }
    Ok(payload)
}

#[cfg(test)]
pub fn prepare(input: &[u8]) -> Result<Vec<u8>> {
    prepare_with_limit(input, STACK)
}
pub fn prepare_with_limit(input: &[u8], limit: u32) -> Result<Vec<u8>> {
    ensure!(
        (ENTRY..=STACK).contains(&limit),
        "invalid SRAM memory limit"
    );
    let image = if input.starts_with(b"\x7fELF") {
        pack(&elf_payload_with_limit(input, limit)?)?
    } else if input.starts_with(b"AIC ") {
        validate(input)?;
        input.to_vec()
    } else {
        bail!("expected a D121 SRAM ELF or AIC image; raw binaries are not accepted")
    };
    ensure!(
        u64::from(LOAD) + image.len() as u64 <= u64::from(limit),
        "AIC overlaps configured stack"
    );
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Sha256;
    fn elf() -> Vec<u8> {
        let mut e = vec![0; 88];
        e[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        e[16..18].copy_from_slice(&2u16.to_le_bytes());
        e[18..20].copy_from_slice(&243u16.to_le_bytes());
        put(&mut e, 20, 1);
        put(&mut e, 24, ENTRY);
        put(&mut e, 28, 52);
        e[42..44].copy_from_slice(&32u16.to_le_bytes());
        e[44..46].copy_from_slice(&1u16.to_le_bytes());
        for (i, v) in [1, 84, ENTRY, ENTRY, 4, 8, 5, 4].iter().enumerate() {
            put(&mut e, 52 + i * 4, *v);
        }
        e[84..88].copy_from_slice(&[0x13, 0, 0, 0]);
        e
    }
    #[test]
    fn configured_stack_also_limits_elf_bss_and_aic_padding() {
        let mut e = elf();
        put(&mut e, 72, 2048);
        assert!(prepare(&e).is_ok());
        assert!(prepare_with_limit(&e, ENTRY + 1024).is_err());
        let image = pack(b"abcd").unwrap();
        assert!(prepare_with_limit(&image, LOAD + 512).is_err());
        assert!(prepare_with_limit(&image, LOAD + 528).is_ok());
    }
    #[test]
    fn vendor_golden_image() {
        let image = prepare(&elf()).unwrap();
        assert_eq!(image.len(), 528);
        assert_eq!(
            Sha256::digest(&image)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            "c81e6a17f32a0aacb56b7efc993f1cf3cabf741465fd5144f92ebda79984b9bf"
        );
    }
    #[test]
    fn corruption_bss_stack_and_truncation() {
        let mut image = pack(b"abcd").unwrap();
        image[256] ^= 1;
        assert!(validate(&image).is_err());
        put(&mut image, 4, 0);
        let sum = checksum(&image);
        put(&mut image, 4, sum);
        assert!(validate(&image).unwrap_err().to_string().contains("MD5"));
        let mut e = elf();
        put(&mut e, 72, 0x5000);
        assert!(prepare(&e).is_err());
        assert!(pack(&vec![0; (STACK - ENTRY) as usize]).is_err());
        for n in 0..88 {
            assert!(prepare(&elf()[..n]).is_err());
        }
        let mut e = elf();
        put(&mut e, 64, 0x40000000);
        assert!(prepare(&e).is_err());
    }
}
