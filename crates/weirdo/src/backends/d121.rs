use super::{ChipInfo, Link, Loader, image};
use anyhow::{Context, Result, bail, ensure};
use std::time::{Duration, Instant};
const ACK: u8 = 6;
const NAK: u8 = 0x15;
const TIMEOUT: Duration = Duration::from_secs(2);
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn crc(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for b in bytes {
        crc ^= u16::from(*b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}
fn frame(block: u8, data: &[u8]) -> Result<Vec<u8>> {
    let mut out = match data.len() {
        1024 => vec![2, block, !block],
        1..=176 => vec![1, block, !block, data.len() as u8],
        _ => bail!("invalid frame size"),
    };
    out.extend_from_slice(data);
    out.extend_from_slice(&crc(data).to_be_bytes());
    Ok(out)
}
fn header(command: u8, length: usize) -> Vec<u8> {
    let mut b = b"UPGC".to_vec();
    b.extend_from_slice(&[1, 1, command, 0]);
    b.extend_from_slice(&(length as u32).to_le_bytes());
    let sum = u32_at(&b, 0)
        .wrapping_add(u32_at(&b, 4))
        .wrapping_add(u32_at(&b, 8));
    b.extend_from_slice(&sum.to_le_bytes());
    b
}
fn response(header: &[u8], command: u8) -> Result<usize> {
    ensure!(header.len() == 16, "truncated response header");
    ensure!(
        &header[..4] == b"UPGR" && header[4..8] == [1, 1, command, 0],
        "ROM command failed or invalid response"
    );
    ensure!(
        u32_at(header, 12)
            == u32_at(header, 0)
                .wrapping_add(u32_at(header, 4))
                .wrapping_add(u32_at(header, 8)),
        "response checksum mismatch"
    );
    let length = u32_at(header, 8) as usize;
    ensure!(length <= 32768, "oversized response");
    Ok(length)
}

pub struct D121<L> {
    link: L,
    tx: u8,
    rx: Option<u8>,
    tag: u32,
}
impl<L: Link> D121<L> {
    pub fn new(link: L) -> Self {
        Self {
            link,
            tx: 1,
            rx: None,
            tag: 0,
        }
    }
    fn read(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut b = vec![0; n];
        self.link.read_exact(&mut b, TIMEOUT)?;
        Ok(b)
    }
    fn ack(&mut self) -> Result<()> {
        ensure!(self.read(1)? == [ACK], "expected ROM ACK");
        Ok(())
    }
    fn send(&mut self, mut data: &[u8]) -> Result<()> {
        self.link.write_all(&[0x11])?;
        self.ack()?;
        while !data.is_empty() {
            let n = if data.len() >= 1024 {
                1024
            } else {
                data.len().min(176)
            };
            let packet = frame(self.tx, &data[..n])?;
            for attempt in 0..3 {
                self.link.write_all(&packet)?;
                let reply = self.read(1)?[0];
                if reply == ACK {
                    break;
                }
                ensure!(reply == NAK && attempt < 2, "ROM rejected frame");
            }
            self.tx = self.tx.wrapping_add(1);
            data = &data[n..];
        }
        Ok(())
    }
    fn receive(&mut self, size: usize) -> Result<Vec<u8>> {
        self.link.write_all(&[0x12])?;
        self.ack()?;
        let mut out = Vec::with_capacity(size);
        let mut retries = 0;
        while out.len() < size {
            let h = self.read(3)?;
            ensure!(h[0] == 1 || h[0] == 2, "invalid frame marker");
            let length = if h[0] == 2 {
                1024
            } else {
                self.read(1)?[0] as usize
            };
            ensure!(
                length > 0 && length <= if h[0] == 2 { 1024 } else { 176 },
                "invalid frame length"
            );
            let bytes = self.read(length)?;
            let received = u16::from_be_bytes(self.read(2)?.try_into().unwrap());
            if h[1] != !h[2] || received != crc(&bytes) {
                retries += 1;
                ensure!(retries <= 3, "repeated corrupt ROM frame");
                self.link.write_all(&[NAK])?;
                continue;
            }
            if self.rx == Some(h[1]) {
                retries += 1;
                ensure!(retries <= 3, "repeated duplicate ROM frame");
                self.link.write_all(&[ACK])?;
                continue;
            }
            if let Some(previous) = self.rx {
                ensure!(
                    h[1] == previous.wrapping_add(1),
                    "ROM frame sequence mismatch"
                );
            }
            ensure!(
                out.len() + length <= size,
                "ROM sent more data than requested"
            );
            self.rx = Some(h[1]);
            out.extend_from_slice(&bytes);
            self.link.write_all(&[ACK])?;
        }
        Ok(out)
    }
    fn transfer(&mut self, data: Option<&[u8]>, size: usize, status: bool) -> Result<Vec<u8>> {
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = b"USBC".to_vec();
        cbw.extend_from_slice(&self.tag.to_le_bytes());
        cbw.extend_from_slice(&(data.map_or(size, |d| d.len()) as u32).to_le_bytes());
        cbw.extend_from_slice(&[
            if data.is_none() { 0x80 } else { 0 },
            0,
            1,
            if data.is_none() { 2 } else { 1 },
        ]);
        cbw.resize(31, 0);
        self.send(&cbw)
            .with_context(|| format!("sending CBW tag {}", self.tag))?;
        let result = if let Some(data) = data {
            self.send(data).with_context(|| {
                format!("sending {} argument bytes for tag {}", data.len(), self.tag)
            })?;
            Vec::new()
        } else {
            self.receive(size)?
        };
        if status {
            let csw = self
                .receive(13)
                .with_context(|| format!("receiving status for tag {}", self.tag))?;
            ensure!(
                &csw[..4] == b"USBS"
                    && u32_at(&csw, 4) == self.tag
                    && u32_at(&csw, 8) == 0
                    && csw[12] == 0,
                "transport status failed or mismatched tag"
            );
        }
        Ok(result)
    }
    fn command(&mut self, command: u8, data: &[u8]) -> Result<Vec<u8>> {
        self.transfer(Some(&header(command, data.len())), 0, true)?;
        if !data.is_empty() {
            self.transfer(Some(data), 0, true)?;
        }
        let h = self.transfer(None, 16, true)?;
        let n = response(&h, command)?;
        if n > 0 {
            self.transfer(None, n, true)
        } else {
            Ok(Vec::new())
        }
    }
    fn hwinfo(&mut self) -> Result<Vec<u8>> {
        let info = self.command(0, &[])?;
        ensure!(
            info.len() >= 41 && info.starts_with(b"HWINFO"),
            "unexpected hardware information"
        );
        Ok(info)
    }
}
impl<L: Link> Loader for D121<L> {
    fn connect(&mut self, initiate: bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(if initiate { 3 } else { 5 });
        if initiate {
            self.link.write_all(b"C")?;
        }
        let mut seen = 0;
        while Instant::now() < deadline {
            let mut byte = [0];
            match self.link.read_exact(
                &mut byte,
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1)),
            ) {
                Ok(()) => (),
                Err(error)
                    if error.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        )
                    }) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
            if initiate && byte[0] == ACK {
                return Ok(());
            }
            // The tested board can keep beaconing after the initial C. Honor
            // its normal beacon handshake in either mode instead of timing out.
            seen = if byte[0] == b'A' { seen + 1 } else { 0 };
            if seen == 2 {
                self.link.write_all(&[ACK])?;
                return Ok(());
            }
        }
        bail!(
            "no D121 ROM handshake; hold BOOT, tap RESET, release BOOT, then retry with --initiate"
        )
    }
    fn info(&mut self) -> Result<ChipInfo> {
        let info = self.hwinfo()?;
        Ok(ChipInfo {
            description:
                "ArtInChip D12x ROM protocol; exact package/board comes from the selected profile"
                    .into(),
            boot_stage: info[40],
        })
    }
    fn run_ram(&mut self, bytes: &[u8]) -> Result<()> {
        image::validate(bytes)?;
        let info = self.hwinfo()?;
        ensure!(
            info[40] == 0,
            "SRAM execution requires ROM boot stage 0; no memory writes sent"
        );
        for (i, block) in bytes.chunks(1024).enumerate() {
            let address = image::LOAD + i as u32 * 1024;
            let mut args = address.to_le_bytes().to_vec();
            args.extend_from_slice(&(block.len() as u32).to_le_bytes());
            let mut write = args.clone();
            write.extend_from_slice(block);
            self.command(2, &write)?;
            ensure!(
                self.command(3, &args)? == block,
                "SRAM readback mismatch at {address:#x}; EXEC not sent"
            );
            eprint!(
                "\rVerified {}/{} SRAM bytes",
                (i * 1024 + block.len()),
                bytes.len()
            );
        }
        eprintln!("; executing.");
        self.transfer(Some(&header(4, 4)), 0, true)
            .context("ROM EXEC header")?;
        // ROM jumps after acknowledging these arguments. No status read: it
        // would consume firmware output or send DC2 into the new application.
        self.transfer(Some(&image::LOAD.to_le_bytes()), 0, false)
            .context("ROM EXEC address")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Mock {
        input: VecDeque<u8>,
        writes: Vec<Vec<u8>>,
    }
    impl Mock {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                input: bytes.into(),
                writes: Vec::new(),
            }
        }
    }
    impl Link for Mock {
        fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
            for b in out {
                *b = self
                    .input
                    .pop_front()
                    .ok_or_else(|| anyhow::anyhow!("mock exhausted"))?;
            }
            Ok(())
        }
        fn write_all(&mut self, data: &[u8]) -> Result<()> {
            self.writes.push(data.to_vec());
            Ok(())
        }
    }
    #[test]
    fn handshake_accepts_ack_or_consecutive_beacons() {
        let mut rom = D121::new(Mock::new(vec![ACK]));
        rom.connect(true).unwrap();
        assert_eq!(rom.link.writes, vec![b"C".to_vec()]);
        for initiate in [false, true] {
            let mut rom = D121::new(Mock::new(b"A?AA".to_vec()));
            rom.connect(initiate).unwrap();
            let expected = if initiate {
                vec![b"C".to_vec(), vec![ACK]]
            } else {
                vec![vec![ACK]]
            };
            assert_eq!(rom.link.writes, expected);
            assert!(rom.link.input.is_empty());
        }
        let mut rom = D121::new(Mock::new(b"A?A".to_vec()));
        assert!(rom.connect(false).is_err());
        assert!(rom.link.writes.is_empty());
    }
    #[test]
    fn crc_frames_and_exec_handoff() {
        assert_eq!(crc(b"123456789"), 0x31c3);
        assert_eq!(
            frame(1, b"123456789").unwrap(),
            b"\x01\x01\xfe\x09123456789\x31\xc3"
        );
        for n in [0, 177, 1023, 1025] {
            assert!(frame(1, &vec![0; n]).is_err());
        }
        let mut input = vec![ACK; 4];
        input.extend_from_slice(b"firmware banner");
        let mut rom = D121::new(Mock::new(input));
        rom.transfer(Some(&image::LOAD.to_le_bytes()), 0, false)
            .unwrap();
        assert_eq!(
            rom.link.input.into_iter().collect::<Vec<_>>(),
            b"firmware banner"
        );
        assert!(!rom.link.writes.contains(&vec![0x12]));
    }
    #[test]
    fn crc_retry_duplicate_and_wrap() {
        let mut input = vec![ACK];
        let mut bad = frame(255, b"a").unwrap();
        *bad.last_mut().unwrap() ^= 1;
        input.extend(bad);
        input.extend(frame(255, b"a").unwrap());
        input.extend(frame(255, b"a").unwrap());
        input.extend(frame(0, b"b").unwrap());
        let mut rom = D121::new(Mock::new(input));
        assert_eq!(rom.receive(2).unwrap(), b"ab");
        assert_eq!(
            rom.link.writes,
            vec![vec![0x12], vec![NAK], vec![ACK], vec![ACK], vec![ACK]]
        );
    }
    #[test]
    fn tag_and_header_errors() {
        let mut input = vec![ACK; 3];
        input.extend(frame(0, b"data").unwrap());
        input.push(ACK);
        let mut csw = b"USBS".to_vec();
        csw.extend(99u32.to_le_bytes());
        csw.extend([0; 5]);
        input.extend(frame(1, &csw).unwrap());
        assert!(
            D121::new(Mock::new(input))
                .transfer(None, 4, true)
                .unwrap_err()
                .to_string()
                .contains("tag")
        );
        let mut h = header(3, 24);
        h[..4].copy_from_slice(b"UPGR");
        let sum = u32_at(&h, 0)
            .wrapping_add(u32_at(&h, 4))
            .wrapping_add(u32_at(&h, 8));
        h[12..].copy_from_slice(&sum.to_le_bytes());
        assert_eq!(response(&h, 3).unwrap(), 24);
        assert!(response(&h, 2).is_err());
        h[15] ^= 1;
        assert!(response(&h, 3).is_err());
    }
    #[test]
    fn invalid_image_sends_nothing() {
        let mut rom = D121::new(Mock::new(vec![]));
        assert!(rom.run_ram(b"not an image").is_err());
        assert!(rom.link.writes.is_empty());
    }

    // Script the device side of complete transfers, including status frames.
    // Assertions below inspect commands sent, not just the final result.
    #[derive(Default)]
    struct Device {
        input: Vec<u8>,
        tag: u32,
        block: u8,
    }
    impl Device {
        fn receive(&mut self, mut bytes: &[u8]) {
            self.input.push(ACK);
            while !bytes.is_empty() {
                let n = if bytes.len() >= 1024 {
                    1024
                } else {
                    bytes.len().min(176)
                };
                self.input.extend(frame(self.block, &bytes[..n]).unwrap());
                self.block = self.block.wrapping_add(1);
                bytes = &bytes[n..];
            }
        }
        fn status(&mut self) {
            let mut csw = b"USBS".to_vec();
            csw.extend(self.tag.to_le_bytes());
            csw.extend([0; 5]);
            self.receive(&csw);
        }
        fn write(&mut self, mut n: usize, status: bool) {
            self.tag += 1;
            self.input.extend([ACK; 3]); // CBW mode/frame, payload mode
            while n > 0 {
                self.input.push(ACK);
                n -= if n >= 1024 { 1024 } else { n.min(176) };
            }
            if status {
                self.status();
            }
        }
        fn read(&mut self, data: &[u8]) {
            self.tag += 1;
            self.input.extend([ACK; 2]);
            self.receive(data);
            self.status();
        }
        fn command(&mut self, cmd: u8, args: usize, reply: &[u8]) {
            self.write(16, true);
            if args > 0 {
                self.write(args, true);
            }
            let mut h = header(cmd, reply.len());
            h[..4].copy_from_slice(b"UPGR");
            let sum = u32_at(&h, 0)
                .wrapping_add(u32_at(&h, 4))
                .wrapping_add(u32_at(&h, 8));
            h[12..].copy_from_slice(&sum.to_le_bytes());
            self.read(&h);
            if !reply.is_empty() {
                self.read(reply);
            }
        }
        fn info(&mut self, stage: u8) {
            let mut info = vec![0; 41];
            info[..6].copy_from_slice(b"HWINFO");
            info[40] = stage;
            self.command(0, 0, &info);
        }
    }
    fn sent_command(rom: &D121<Mock>, command: u8) -> bool {
        rom.link.writes.iter().any(|b| {
            b.windows(8)
                .any(|w| w == [b'U', b'P', b'G', b'C', 1, 1, command, 0])
        })
    }
    #[test]
    fn wrong_stage_cannot_write_memory() {
        let mut device = Device::default();
        device.info(1);
        let mut rom = D121::new(Mock::new(device.input));
        let error = rom.run_ram(&image::pack(&[0; 16]).unwrap()).unwrap_err();
        assert!(error.to_string().contains("stage 0"));
        assert!(!sent_command(&rom, 2));
        assert!(!sent_command(&rom, 4));
        assert!(rom.link.input.is_empty());
    }
    #[test]
    fn readback_mismatch_cannot_execute() {
        let image = image::pack(&[0; 16]).unwrap();
        let mut device = Device::default();
        device.info(0);
        device.command(2, 8 + image.len(), &[]);
        let mut corrupt = image.clone();
        corrupt[256] ^= 1;
        device.command(3, 8, &corrupt);
        let mut rom = D121::new(Mock::new(device.input));
        assert!(
            rom.run_ram(&image)
                .unwrap_err()
                .to_string()
                .contains("readback")
        );
        assert!(sent_command(&rom, 2));
        assert!(!sent_command(&rom, 4));
        assert!(rom.link.input.is_empty());
    }
    #[test]
    fn complete_upload_preserves_first_firmware_bytes() {
        let image = image::pack(&[0x5a; 1400]).unwrap();
        let mut device = Device::default();
        device.info(0);
        for block in image.chunks(1024) {
            device.command(2, 8 + block.len(), &[]);
            device.command(3, 8, block);
        }
        device.write(16, true);
        device.write(4, false);
        device.input.extend(b"firmware banner");
        let mut rom = D121::new(Mock::new(device.input));
        rom.run_ram(&image).unwrap();
        assert!(sent_command(&rom, 4));
        assert_eq!(
            rom.link.input.into_iter().collect::<Vec<_>>(),
            b"firmware banner"
        );
    }
}
