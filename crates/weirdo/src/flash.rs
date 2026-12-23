//! Native D121 flash-agent client. No shell tools or Python runtime.
use crate::{
    backends::{Link, Loader, d121::D121},
    project::{self, Project},
    serial::Connection,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use weird_chip_config::nor::Profile;
use weird_flash_protocol as wire;
#[cfg(test)]
const CAPACITY: u32 = Profile::P25q128.capacity();
#[cfg(test)]
const SECTOR: u32 = Profile::P25q128.erase_size();

pub struct Agent<'a, L: Link> {
    link: &'a mut L,
    sequence: u32,
    pub id: [u8; 3],
    pub profile: Profile,
}
impl<'a, L: Link> Agent<'a, L> {
    pub fn attach(link: &'a mut L) -> Result<Self> {
        let mut a = Self {
            link,
            sequence: 0,
            id: [0; 3],
            profile: Profile::P25q128,
        };
        let info = a
            .request(wire::INFO, 0, 0, &[])
            .context("querying SRAM flash agent")?;
        ensure!(info.len() == 12 && info[3] == 2, "unsupported flash agent");
        a.id.copy_from_slice(&info[..3]);
        a.profile = Profile::from_jedec(a.id).context("unsupported NOR identity")?;
        ensure!(
            a.id == a.profile.jedec()
                && u32::from_le_bytes(info[4..8].try_into()?) == a.profile.capacity()
                && u32::from_le_bytes(info[8..12].try_into()?) == a.profile.erase_size(),
            "unsupported NOR geometry"
        );
        Ok(a)
    }
    fn request(&mut self, op: u8, address: u32, length: u16, data: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            wire::payload_len(op, length as usize) == Some(data.len()),
            "invalid flash request"
        );
        let seq = self.sequence;
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("flash sequence exhausted")?;
        let mut request = wire::header(wire::REQUEST, seq, address, length, op).to_vec();
        request.extend_from_slice(data);
        request.extend_from_slice(&wire::crc32(&request).to_le_bytes());
        self.link.write_all(&request)?;
        // Startup text can precede the first binary response. All scans have a
        // deadline; no mutation is retried after an uncertain response.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut matched = 0;
        while matched < 4 {
            let mut b = [0];
            let left = deadline.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "flash response deadline");
            self.link.read_exact(&mut b, left)?;
            matched = if b[0] == wire::RESPONSE[matched] {
                matched + 1
            } else {
                usize::from(b[0] == b'W')
            };
        }
        let mut response = wire::RESPONSE.to_vec();
        response.resize(16, 0);
        self.link
            .read_exact(&mut response[4..], Duration::from_secs(2))?;
        let returned = u16::from_le_bytes(response[12..14].try_into()?) as usize;
        ensure!(returned <= wire::MAX_DATA, "oversized flash response");
        response.resize(20 + returned, 0);
        self.link
            .read_exact(&mut response[16..], Duration::from_secs(3))?;
        ensure!(
            wire::crc32(&response[..16 + returned])
                == u32::from_le_bytes(response[16 + returned..].try_into()?),
            "flash response CRC mismatch; reset before retrying a mutation"
        );
        ensure!(
            response[4..12] == request[4..12] && response[15] == 0,
            "flash response identity mismatch"
        );
        ensure!(
            response[14] == 0,
            "flash agent rejected operation {op} at {address:#x}: status {}",
            response[14]
        );
        Ok(response[16..16 + returned].to_vec())
    }
    fn read(&mut self, address: u32, length: u16) -> Result<Vec<u8>> {
        for attempt in 1..=3 {
            match self.request(wire::READ, address, length, &[]) {
                Ok(b) => {
                    ensure!(b.len() == length as usize, "short flash read");
                    return Ok(b);
                }
                Err(error) => {
                    let timed_out = error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut);
                    if !timed_out || attempt == 3 {
                        return Err(error).with_context(|| {
                            format!(
                                "reading NOR at {address:#010x}, {length} bytes, attempt {attempt}"
                            )
                        });
                    }
                    // Only READ is retried, with a fresh sequence. Do not reset
                    // the session or replay an ARM/ERASE/PROGRAM request. The
                    // caller advances its file/hash only after a valid reply.
                    eprintln!("Read timed out at {address:#010x}; retry {attempt}/2");
                }
            }
        }
        unreachable!()
    }
    fn read_all(&mut self, mut consume: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        for address in (0..self.profile.capacity()).step_by(wire::MAX_DATA) {
            consume(&self.read(address, wire::MAX_DATA as u16)?)?;
            if (address + wire::MAX_DATA as u32).is_multiple_of(1024 * 1024) {
                eprintln!(
                    "Read {}/{} MiB",
                    (address + wire::MAX_DATA as u32) / (1024 * 1024),
                    self.profile.capacity() / (1024 * 1024)
                );
            }
        }
        Ok(())
    }
    /// Back up the entire device, sync to disk, and compare a second full read.
    /// The completion manifest is created only after the second read agrees.
    pub fn backup(&mut self, path: &Path, project: &Project) -> Result<Backup> {
        ensure!(
            !manifest_path(path).exists(),
            "backup manifest already exists"
        );
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .with_context(|| format!("creating backup {}", path.display()))?;
        let mut hash = Sha256::new();
        eprintln!(
            "Backing up all {} bytes to {}",
            self.profile.capacity(),
            path.display()
        );
        self.read_all(|bytes| {
            file.write_all(bytes)?;
            hash.update(bytes);
            Ok(())
        })?;
        file.sync_all()?;
        let sha256 = hex(&hash.finalize());
        eprintln!("Verifying backup with a second complete device read");
        let mut verify = Sha256::new();
        self.read_all(|bytes| {
            verify.update(bytes);
            Ok(())
        })?;
        ensure!(
            sha256 == hex(&verify.finalize()),
            "flash changed or backup read differs; backup is incomplete"
        );
        let backup = Backup {
            schema: 1,
            chip: project.resolved.board.chip.clone(),
            board: project.resolved.board.id.clone(),
            jedec: self.id,
            capacity: self.profile.capacity(),
            sha256,
        };
        let mut manifest = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(manifest_path(path))?;
        manifest.write_all(toml::to_string_pretty(&backup)?.as_bytes())?;
        manifest.sync_all()?;
        eprintln!("Backup verified: {}", backup.sha256);
        Ok(backup)
    }
    pub fn program(&mut self, bytes: &[u8]) -> Result<()> {
        self.program_at(0, bytes)
    }
    /// Program the checked application before its first stage. Neither the
    /// secondary ROM slot nor the filesystem is part of an armed write range.
    pub fn program_application(
        &mut self,
        layout: &weird_board_config::FlashLayout,
        loader: &[u8],
        application: &[u8],
    ) -> Result<()> {
        layout.validate()?;
        ensure!(
            !loader.is_empty() && loader.len() <= 0x20000,
            "first stage exceeds primary ROM slot"
        );
        ensure!(
            !application.is_empty() && application.len() <= layout.application.size as usize,
            "application exceeds flash partition"
        );
        self.program_at(layout.application.offset, application)?;
        self.program_at(0, loader)
    }
    fn program_at(&mut self, start: u32, bytes: &[u8]) -> Result<()> {
        ensure!(
            !bytes.is_empty()
                && bytes.len() <= self.profile.capacity() as usize
                && start.is_multiple_of(self.profile.erase_size())
                && start
                    .checked_add(bytes.len() as u32)
                    .is_some_and(|end| end <= self.profile.capacity()),
            "invalid flash image size"
        );
        let end = start
            + (bytes.len() as u32).div_ceil(self.profile.erase_size()) * self.profile.erase_size();
        let mut range = start.to_le_bytes().to_vec();
        range.extend_from_slice(&end.to_le_bytes());
        self.request(wire::ARM, 0, 8, &range)?;
        // Read/modify/write sector boundaries. Program the header sector last:
        // a mixed payload fails its checksum; an old valid header may remain
        // until this final sector is written. This is not an atomic update.
        let mut offsets: Vec<_> = (start..end)
            .step_by(self.profile.erase_size() as usize)
            .collect();
        offsets.rotate_left(1);
        for offset in offsets {
            let mut old = Vec::with_capacity(self.profile.erase_size() as usize);
            for at in (offset..offset + self.profile.erase_size()).step_by(1024) {
                old.extend(self.read(at, 1024)?);
            }
            let mut desired = old.clone();
            let index = (offset - start) as usize;
            let count = (bytes.len() - index).min(self.profile.erase_size() as usize);
            desired[..count].copy_from_slice(&bytes[index..index + count]);
            if old == desired {
                continue;
            }
            self.request(wire::ERASE, offset, 0, &[])?;
            for (page, chunk) in desired.chunks(256).enumerate() {
                if chunk.iter().any(|b| *b != 255) {
                    self.request(
                        wire::PROGRAM,
                        offset + page as u32 * 256,
                        chunk.len() as u16,
                        chunk,
                    )?;
                }
            }
            for (chunk, expected) in desired.chunks(1024).enumerate() {
                ensure!(
                    self.read(offset + chunk as u32 * 1024, expected.len() as u16)? == expected,
                    "flash readback differs at {offset:#x}"
                );
            }
            eprintln!("Verified sector {offset:#08x}");
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    schema: u32,
    chip: String,
    board: String,
    jedec: [u8; 3],
    capacity: u32,
    sha256: String,
}
fn manifest_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".toml");
    name.into()
}
pub fn read_dump(path: &Path, project: &Project) -> Result<Vec<u8>> {
    let metadata = manifest_path(path);
    let m: Backup = toml::from_str(&fs::read_to_string(&metadata).with_context(|| {
        format!("reading dump metadata {}; keep the manifest produced by weirdo dump alongside the binary", metadata.display())
    })?)?;
    let profile = Profile::from_jedec(m.jedec).context("unsupported backup device")?;
    ensure!(
        m.schema == 1
            && m.chip == project.resolved.board.chip
            && m.jedec == profile.jedec()
            && m.capacity == profile.capacity(),
        "backup metadata does not match selected chip"
    );
    ensure!(
        fs::metadata(path)?.len() == u64::from(profile.capacity()),
        "backup size mismatch"
    );
    let bytes = fs::read(path)?;
    ensure!(
        bytes.len() == profile.capacity() as usize && hex(&Sha256::digest(&bytes)) == m.sha256,
        "backup size or SHA256 mismatch"
    );
    Ok(bytes)
}
pub fn agent_image(project: &Project) -> Result<Vec<u8>> {
    let mut config = project.config.clone();
    config.framework = weird_board_config::Framework::Rust;
    config.manifest_path = Some(crate::sdk::payloads_manifest()?);
    config.bin = Some("d121bav-flash-agent".into());
    config.features = vec!["flash-agent".into()];
    let mut resolved = project.resolved.clone();
    resolved.runtime = "none".into();
    resolved.memory = Default::default();
    resolved.linker_script = None;
    resolved.flash = None;
    let agent = Project {
        root: project.root.clone(),
        name: format!("{}-flash-agent", project.name),
        config,
        resolved,
    };
    let path = project::build(&agent, None)?;
    project::prepare(&agent, &project::read_image(&path)?)
}
pub fn upload(link: &mut Connection, image: &[u8], initiate: bool) -> Result<()> {
    let mut rom = D121::new(&mut *link);
    rom.connect(initiate)?;
    rom.run_ram(image)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut line = Vec::new();
    loop {
        let mut b = [0];
        let left = deadline.saturating_duration_since(Instant::now());
        ensure!(
            !left.is_zero(),
            "flash agent did not become ready: {}",
            String::from_utf8_lossy(&line)
        );
        link.read_exact(&mut b, left)
            .with_context(|| format!("flash agent startup: {}", String::from_utf8_lossy(&line)))?;
        line.push(b[0]);
        if line.ends_with(b"\r\nREADY\r\n") {
            break;
        }
        ensure!(
            line.len() < 1024 && !line.ends_with(b"FAILED\r\n"),
            "flash agent initialization failed: {}",
            String::from_utf8_lossy(&line)
        );
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Agent<'_, Connection> {
    pub fn set_baud(&mut self, baud: u32) -> Result<()> {
        self.request(wire::BAUD, 0, 4, &baud.to_le_bytes())
            .context("requesting agent baud change")?;
        std::thread::sleep(Duration::from_millis(150));
        self.link.port.set_baud_rate(baud)?;
        self.link.port.write_data_terminal_ready(false)?;
        self.link.port.write_request_to_send(false)?;
        self.request(wire::INFO, 0, 0, &[])
            .context("querying agent after baud change")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Mock {
        bytes: Vec<u8>,
        incoming: VecDeque<u8>,
        mutations: Vec<(u8, u32)>,
        range: Option<(u32, u32)>,
        corrupt_program: bool,
        drop_reads: usize,
        drop_program_response: bool,
        read_requests: Vec<(u32, u32)>,
    }
    impl Mock {
        fn new() -> Self {
            Self {
                bytes: vec![0xa5; 8192],
                incoming: VecDeque::new(),
                mutations: vec![],
                range: None,
                corrupt_program: false,
                drop_reads: 0,
                drop_program_response: false,
                read_requests: vec![],
            }
        }
    }
    impl Link for Mock {
        fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
            for b in out {
                *b = self.incoming.pop_front().ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "test response exhausted")
                })?;
            }
            Ok(())
        }
        fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
            assert_eq!(&bytes[..4], wire::REQUEST);
            assert_eq!(
                wire::crc32(&bytes[..bytes.len() - 4]),
                u32::from_le_bytes(bytes[bytes.len() - 4..].try_into()?)
            );
            let seq = u32::from_le_bytes(bytes[4..8].try_into()?);
            let address = u32::from_le_bytes(bytes[8..12].try_into()?);
            let len = u16::from_le_bytes(bytes[12..14].try_into()?) as usize;
            let op = bytes[14];
            let mut data = vec![];
            match op {
                wire::INFO => {
                    data.extend([0x85, 0x20, 0x18, 2]);
                    data.extend(CAPACITY.to_le_bytes());
                    data.extend(SECTOR.to_le_bytes());
                }
                wire::READ => {
                    self.read_requests.push((seq, address));
                    if self.drop_reads > 0 {
                        self.drop_reads -= 1;
                        return Ok(());
                    }
                    data.extend(&self.bytes[address as usize..address as usize + len]);
                }
                wire::ARM => {
                    self.range = Some((
                        u32::from_le_bytes(bytes[16..20].try_into()?),
                        u32::from_le_bytes(bytes[20..24].try_into()?),
                    ))
                }
                wire::ERASE | wire::PROGRAM => {
                    let size = if op == wire::ERASE { 4096 } else { len };
                    assert!(
                        self.range
                            .is_some_and(|(a, b)| address >= a && address + size as u32 <= b)
                    );
                    self.mutations.push((op, address));
                    if op == wire::ERASE {
                        self.bytes[address as usize..address as usize + size].fill(255);
                    } else {
                        self.bytes[address as usize..address as usize + size]
                            .copy_from_slice(&bytes[16..16 + size]);
                    }
                }
                _ => panic!("unexpected opcode"),
            }
            if op == wire::PROGRAM && self.drop_program_response {
                return Ok(());
            }
            let mut response =
                wire::header(wire::RESPONSE, seq, address, data.len() as u16, 0).to_vec();
            response.extend(data);
            let crc =
                wire::crc32(&response) ^ u32::from(op == wire::PROGRAM && self.corrupt_program);
            response.extend(crc.to_le_bytes());
            self.incoming.extend(response);
            Ok(())
        }
    }
    #[test]
    fn timed_out_read_retries_same_range_with_new_sequence() {
        let mut bus = Mock::new();
        bus.drop_reads = 1;
        let mut agent = Agent::attach(&mut bus).unwrap();
        assert_eq!(agent.read(1024, 512).unwrap(), vec![0xa5; 512]);
        assert_eq!(bus.read_requests, [(1, 1024), (2, 1024)]);
        assert!(bus.mutations.is_empty());
    }
    #[test]
    fn read_timeouts_are_bounded() {
        let mut bus = Mock::new();
        bus.drop_reads = 10;
        let error = Agent::attach(&mut bus)
            .unwrap()
            .read(2048, 512)
            .unwrap_err();
        assert!(error.to_string().contains("0x00000800"));
        assert!(error.to_string().contains("attempt 3"));
        assert_eq!(bus.read_requests, [(1, 2048), (2, 2048), (3, 2048)]);
        assert!(bus.mutations.is_empty());
    }
    #[test]
    fn timed_out_write_response_stops_without_retry() {
        let mut bus = Mock::new();
        bus.drop_program_response = true;
        assert!(Agent::attach(&mut bus).unwrap().program(&[0; 512]).is_err());
        assert_eq!(bus.mutations, [(wire::ERASE, 0), (wire::PROGRAM, 0)]);
    }
    #[test]
    fn partial_sector_and_header_last() {
        let mut bus = Mock::new();
        // Unrelated flash must not be read, erased, or programmed.
        bus.bytes.resize(3 * SECTOR as usize, 0x5a);
        let image = vec![0x3c; 5001];
        Agent::attach(&mut bus).unwrap().program(&image).unwrap();
        assert_eq!(bus.bytes[..5001], image);
        assert!(bus.bytes[5001..8192].iter().all(|b| *b == 0xa5));
        assert!(bus.bytes[8192..].iter().all(|b| *b == 0x5a));
        assert!(bus.read_requests.iter().all(|(_, address)| *address < 8192));
        let erased: Vec<_> = bus
            .mutations
            .iter()
            .filter(|(op, _)| *op == wire::ERASE)
            .map(|(_, a)| *a)
            .collect();
        assert_eq!(erased, [4096, 0]);
        bus.mutations.clear();
        Agent::attach(&mut bus).unwrap().program(&image).unwrap();
        assert!(bus.mutations.is_empty());
    }
    #[test]
    fn application_update_preserves_secondary_slot_filesystem_and_neighbors() {
        use weird_board_config::{FlashLayout, MemoryRegion};
        let layout = FlashLayout {
            application: MemoryRegion {
                offset: 0x40000,
                size: 0x20000,
            },
            filesystem: Some(MemoryRegion {
                offset: 0x60000,
                size: 0x20000,
            }),
        };
        let mut bus = Mock::new();
        bus.bytes.resize(0x80000, 0x5a);
        let before = bus.bytes.clone();
        let loader = vec![0x12; 7000];
        let app = vec![0x34; 9000];
        Agent::attach(&mut bus)
            .unwrap()
            .program_application(&layout, &loader, &app)
            .unwrap();
        assert_eq!(&bus.bytes[..7000], &loader);
        assert_eq!(&bus.bytes[7000..0x40000], &before[7000..0x40000]);
        assert_eq!(&bus.bytes[0x40000..0x40000 + 9000], &app);
        assert_eq!(&bus.bytes[0x40000 + 9000..], &before[0x40000 + 9000..]);
        let erased: Vec<_> = bus
            .mutations
            .iter()
            .filter(|(op, _)| *op == wire::ERASE)
            .map(|(_, a)| *a)
            .collect();
        assert_eq!(erased, [0x41000, 0x42000, 0x40000, 0x1000, 0]);
        bus.mutations.clear();
        let mut bad = layout.clone();
        bad.filesystem.as_mut().unwrap().offset = 0x41000;
        assert!(
            Agent::attach(&mut bus)
                .unwrap()
                .program_application(&bad, &loader, &app)
                .is_err()
        );
        assert!(bus.mutations.is_empty());
        Agent::attach(&mut bus)
            .unwrap()
            .program_application(&layout, &loader, &app)
            .unwrap();
        assert!(bus.mutations.is_empty());
    }
    #[test]
    fn corrupt_write_response_stops_without_retry() {
        let mut bus = Mock::new();
        bus.corrupt_program = true;
        let error = Agent::attach(&mut bus)
            .unwrap()
            .program(&[0; 512])
            .unwrap_err();
        assert!(error.to_string().contains("CRC"));
        assert_eq!(bus.mutations, [(wire::ERASE, 0), (wire::PROGRAM, 0)]);
    }
    #[test]
    fn dump_completion_and_binary_input_validation() {
        let root = std::env::temp_dir().join(format!("weirdo-backup-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let config = toml::from_str("board='guition-jc4827q343'").unwrap();
        let project = Project {
            resolved: weird_board_config::resolve(&root, &config).unwrap(),
            root: root.clone(),
            name: "test".into(),
            config,
        };
        let path = root.join("factory.bin");
        let mut bus = Mock::new();
        bus.bytes.resize(CAPACITY as usize, 0xa5);
        let failed_path = root.join("interrupted.bin");
        bus.drop_reads = 3;
        assert!(
            Agent::attach(&mut bus)
                .unwrap()
                .backup(&failed_path, &project)
                .is_err()
        );
        assert!(!manifest_path(&failed_path).exists());
        assert!(read_dump(&failed_path, &project).is_err());
        assert!(bus.mutations.is_empty());
        fs::remove_file(failed_path).unwrap();
        Agent::attach(&mut bus)
            .unwrap()
            .backup(&path, &project)
            .unwrap();
        assert_eq!(read_dump(&path, &project).unwrap(), bus.bytes);
        assert!(
            Agent::attach(&mut bus)
                .unwrap()
                .backup(&path, &project)
                .is_err()
        );
        bus.bytes[CAPACITY as usize - 1] ^= 1;
        assert!(bus.mutations.is_empty());
        fs::write(&path, &bus.bytes).unwrap();
        assert!(read_dump(&path, &project).is_err());
        fs::write(&path, [0; 16]).unwrap();
        assert!(read_dump(&path, &project).is_err());
        fs::remove_file(manifest_path(&path)).unwrap();
        assert!(read_dump(&path, &project).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
