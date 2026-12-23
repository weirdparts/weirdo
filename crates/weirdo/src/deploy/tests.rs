use super::fs::Filesystem;
use super::*;
use crate::backends::Link;
use anyhow::{Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

#[derive(Clone, Default)]
pub(super) struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    dirs: BTreeSet<String>,
    pub(super) mutations: usize,
    pub(super) fail_at: Option<usize>,
}
impl Disk {
    fn mutate(&mut self) -> Result<()> {
        self.mutations += 1;
        if self.fail_at == Some(self.mutations) {
            bail!("injected power loss");
        }
        Ok(())
    }
}
impl Filesystem for Disk {
    fn read(&mut self, p: &str) -> Result<Option<Vec<u8>>> {
        ensure!(!self.dirs.contains(p), "is a directory");
        Ok(self.files.get(p).cloned())
    }
    fn write(&mut self, p: &str, b: &[u8]) -> Result<()> {
        self.mutate()?;
        self.files.insert(p.into(), b.to_vec());
        Ok(())
    }
    fn rename(&mut self, a: &str, b: &str) -> Result<()> {
        self.mutate()?;
        let bytes = self.files.remove(a).context("missing source")?;
        self.files.insert(b.into(), bytes);
        Ok(())
    }
    fn remove(&mut self, p: &str) -> Result<()> {
        self.mutate()?;
        self.files.remove(p);
        Ok(())
    }
    fn mkdir(&mut self, p: &str) -> Result<()> {
        self.mutate()?;
        ensure!(!self.files.contains_key(p), "file blocks directory");
        self.dirs.insert(p.into());
        Ok(())
    }
    fn list(&mut self, p: &str) -> Result<Vec<String>> {
        ensure!(self.dirs.contains(p), "missing directory");
        let prefix = format!("{p}/");
        Ok(self
            .files
            .keys()
            .chain(&self.dirs)
            .filter_map(|x| x.strip_prefix(&prefix))
            .filter(|x| !x.contains('/'))
            .map(String::from)
            .collect())
    }
    fn rmdir(&mut self, p: &str) -> Result<()> {
        self.mutate()?;
        ensure!(self.list(p)?.is_empty(), "directory not empty");
        self.dirs.remove(p);
        Ok(())
    }
}
fn manifest() -> Manifest {
    Manifest {
        schema: 1,
        environment: "test".into(),
        ..Default::default()
    }
}
fn modules(value: &str, extra: bool) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::from([(
        "/lib/probe.py".into(),
        format!("VALUE={value}\n").into_bytes(),
    )]);
    if extra {
        files.insert("/lib/nested/old.py".into(), b"OLD=1\n".to_vec());
    }
    files
}
#[test]
fn install_update_remove_preserves_user_files() -> Result<()> {
    let mut disk = Disk::default();
    disk.files.insert("/user.txt".into(), b"mine".to_vec());
    transaction::recover(&mut disk)?;
    transaction::apply(&mut disk, modules("1", true), manifest(), true)?;
    transaction::apply(&mut disk, modules("2", false), manifest(), false)?;
    assert!(!disk.files.contains_key("/lib/nested/old.py"));
    assert_eq!(disk.files["/lib/probe.py"], b"VALUE=2\n");
    let before = disk.files.clone();
    assert_eq!(
        transaction::apply(&mut disk, modules("2", false), manifest(), false)?,
        0
    );
    assert_eq!(before, disk.files);
    transaction::apply(&mut disk, BTreeMap::new(), manifest(), false)?;
    assert_eq!(disk.files["/user.txt"], b"mine");
    assert!(!disk.files.contains_key("/lib/probe.py"));
    assert_eq!(disk.files["/boot.py"], transaction::BOOTSTRAP);
    Ok(())
}
#[test]
fn refuses_user_edits_unmanaged_files_and_import_collisions() -> Result<()> {
    for path in ["/lib/probe.py", "/lib/probe.mpy", "/boot.py"] {
        let mut disk = Disk::default();
        disk.files.insert(path.into(), b"user file".to_vec());
        let before = disk.files.clone();
        assert!(transaction::apply(&mut disk, modules("1", false), manifest(), true).is_err());
        assert_eq!(disk.files, before);
    }
    let mut disk = Disk::default();
    transaction::apply(&mut disk, modules("1", false), manifest(), false)?;
    disk.files
        .insert("/lib/probe.py".into(), b"user edit".to_vec());
    let before = disk.files.clone();
    assert!(transaction::apply(&mut disk, modules("2", false), manifest(), false).is_err());
    assert_eq!(disk.files, before);
    Ok(())
}
#[test]
fn every_interrupted_update_recovers_old_or_complete_new_set() -> Result<()> {
    let mut original = Disk::default();
    transaction::apply(&mut original, modules("1", true), manifest(), true)?;
    let mut completed = original.clone();
    completed.mutations = 0;
    transaction::apply(&mut completed, modules("2", false), manifest(), false)?;
    for fail in 1..=completed.mutations {
        let mut disk = original.clone();
        disk.mutations = 0;
        disk.fail_at = Some(fail);
        assert!(
            transaction::apply(&mut disk, modules("2", false), manifest(), false).is_err(),
            "failure {fail}"
        );
        disk.fail_at = None;
        transaction::recover(&mut disk).with_context(|| format!("recover failure {fail}"))?;
        assert!(
            disk.files == original.files || disk.files == completed.files,
            "mixed package set at failure {fail}"
        );
        let recovered = disk.files.clone();
        transaction::recover(&mut disk)?;
        assert_eq!(disk.files, recovered);
    }
    Ok(())
}
#[test]
fn recovery_itself_can_be_interrupted() -> Result<()> {
    let mut original = Disk::default();
    transaction::apply(&mut original, modules("1", true), manifest(), false)?;
    let mut staged = None;
    for fail in 1..80 {
        let mut disk = original.clone();
        disk.mutations = 0;
        disk.fail_at = Some(fail);
        let _ = transaction::apply(&mut disk, modules("2", false), manifest(), false);
        if disk.files.contains_key("/.weirdo-deploy/journal")
            && disk.files.get("/lib/probe.py") == Some(&b"VALUE=2\n".to_vec())
            && !disk.files.contains_key("/.weirdo-deploy/committed")
        {
            staged = Some(disk);
            break;
        }
    }
    let staged = staged.context("test did not interrupt commit")?;
    let mut successful = staged.clone();
    successful.mutations = 0;
    successful.fail_at = None;
    transaction::recover(&mut successful)?;
    for fail in 1..=successful.mutations {
        let mut disk = staged.clone();
        disk.mutations = 0;
        disk.fail_at = Some(fail);
        let _ = transaction::recover(&mut disk);
        disk.fail_at = None;
        transaction::recover(&mut disk)?;
        assert_eq!(disk.files, original.files, "recovery failure {fail}");
    }
    Ok(())
}
#[test]
fn rejects_unsafe_paths_and_incompatible_bytecode() {
    for path in [
        "../x.py",
        "/x.py",
        "a//b.py",
        "a/../b.py",
        ".hidden.py",
        "x\\x.py",
        "x.py\n",
        "x.so",
    ] {
        assert!(transaction::package_path(path).is_err(), "{path}");
    }
    assert!(mpy_check(b"M\x06\0\x1f", 6, 31).is_ok());
    for (bytes, vm, bits) in [
        (b"M\x06\0\x1f", 0, 31),
        (b"M\x05\0\x1f", 6, 31),
        (b"M\x06\x04\x1f", 6, 31),
        (b"M\x06\0\x3f", 6, 31),
    ] {
        assert!(mpy_check(bytes, vm, bits).is_err());
    }
}
#[derive(Default)]
struct Transcript {
    read: VecDeque<u8>,
    writes: Vec<Vec<u8>>,
}
impl Link for Transcript {
    fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
        for b in out {
            *b = self.read.pop_front().context("transcript exhausted")?;
        }
        Ok(())
    }
    fn write_all(&mut self, b: &[u8]) -> Result<()> {
        self.writes.push(b.to_vec());
        Ok(())
    }
}
#[test]
fn raw_paste_flow_control_and_stderr_framing() -> Result<()> {
    let mut t = Transcript::default();
    t.read.extend(b">>> raw REPL; CTRL-B to exit\r\n>MPY: soft reboot\r\nraw REPL; CTRL-B to exit\r\n>R\x01\x04\0\x01\x01\x04result\r\n\x04\x04>R\0OK\x04Traceback\r\nValueError: bad\r\n\x04>".iter().copied());
    let mut repl = Repl::connect(t)?;
    assert_eq!(repl.exec("print(1)")?, "result\n");
    assert!(
        repl.exec("fail()")
            .unwrap_err()
            .to_string()
            .contains("ValueError: bad")
    );
    Ok(())
}

#[test]
fn connection_retries_lost_startup_interrupt_but_not_disconnects() -> Result<()> {
    struct StartingVm {
        transcript: Transcript,
        disconnected: bool,
        writes: std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>,
    }
    impl Link for StartingVm {
        fn read_exact(&mut self, out: &mut [u8], wait: Duration) -> Result<()> {
            if self.disconnected {
                return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into());
            }
            if self.transcript.writes.len() == 1 {
                std::thread::sleep(wait);
                return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
            }
            self.transcript.read_exact(out, wait)
        }
        fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
            self.writes.borrow_mut().push(bytes.to_vec());
            self.transcript.write_all(bytes)
        }
    }
    let mut t = Transcript::default();
    t.read.extend(
        b">>> raw REPL; CTRL-B to exit\r\n>MPY: soft reboot\r\nraw REPL; CTRL-B to exit\r\n>"
            .iter()
            .copied(),
    );
    let writes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    Repl::connect(StartingVm {
        transcript: t,
        disconnected: false,
        writes: writes.clone(),
    })?;
    assert_eq!(
        *writes.borrow(),
        [
            b"\r\x03\x03\x02".to_vec(),
            b"\r\x03\x03\x02".to_vec(),
            b"\x01".to_vec(),
            b"\x04".to_vec()
        ]
    );
    writes.borrow_mut().clear();
    assert!(
        Repl::connect(StartingVm {
            transcript: Transcript::default(),
            disconnected: true,
            writes: writes.clone()
        })
        .is_err()
    );
    assert_eq!(writes.borrow().len(), 1);
    Ok(())
}

/// Explicit hardware acceptance; never run in ordinary cargo test or CI.
#[test]
#[ignore = "requires an idle MicroPython board; writes only managed probe packages"]
fn hardware_packages() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT").context("set WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    transaction::recover(&mut r)?;
    ensure!(
        r.read(transaction::MANIFEST)?.is_none(),
        "hardware fixture requires no existing managed deployment"
    );
    let saved = r.read("/weird-validation.txt")?;
    let finalizer = r.read("/finalizer.txt")?;
    ensure!(
        r.read("/boot.py")?.is_none(),
        "hardware fixture won't change user boot.py"
    );
    let files = |n| {
        BTreeMap::from([(
            "/lib/weirdo_deploy_probe.py".into(),
            format!("VALUE={n}\n").into_bytes(),
        )])
    };
    transaction::apply(&mut r, files(1), manifest(), true)?;
    assert!(r.exec("import sys\nsys.path.insert(1,'/lib')\nimport weirdo_deploy_probe\nassert weirdo_deploy_probe.VALUE==1\nprint('DEPLOY IMPORT 1 PASS')")?.contains("PASS"));
    transaction::apply(&mut r, files(2), manifest(), false)?;
    r.finish(false)?;
    drop(r);
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    assert!(r.exec("import sys\nsys.path.insert(1,'/lib')\nimport weirdo_deploy_probe\nassert weirdo_deploy_probe.VALUE==2\nprint('DEPLOY RESET IMPORT 2 PASS')")?.contains("PASS"));
    transaction::apply(&mut r, BTreeMap::new(), manifest(), false)?;
    assert!(r.read("/lib/weirdo_deploy_probe.py")?.is_none());
    assert_eq!(r.read("/weird-validation.txt")?, saved);
    assert_eq!(r.read("/finalizer.txt")?, finalizer);
    // Leave the verified /lib bootstrap and an empty manifest for later deployments.
    r.finish(true)?;
    println!(
        "PASS: package install, import, update, raw soft reset, removal, existing-file preservation, and demo restart requested"
    );
    Ok(())
}

#[test]
#[ignore = "requires the managed CLI Probe fixture deployed on a MicroPython board"]
fn hardware_friendly_boot_import() -> Result<()> {
    fn until(c: &mut Connection, end: &[u8]) -> Result<Vec<u8>> {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut out = Vec::new();
        while !out.ends_with(end) {
            ensure!(out.len() < 65536, "response too large");
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            ensure!(!left.is_zero(), "friendly REPL timed out");
            let mut b = [0];
            c.read_exact(&mut b, left)?;
            out.push(b[0]);
        }
        Ok(out)
    }
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut c = Connection::open(&port, 115200)?;
    c.write_all(b"\r\x03\x03\x02")?;
    until(&mut c, b">>> ")?;
    c.write_all(b"import sys; import weirdo_deploy_probe; assert weirdo_deploy_probe.VALUE == 42; assert sys.path.index('/lib') < sys.path.index('.frozen'); print('DEPLOY_BOOT_'+'PASS')\r")?;
    let output = until(&mut c, b"DEPLOY_BOOT_PASS\r\n")?;
    ensure!(
        output
            .windows(b"DEPLOY_BOOT_PASS".len())
            .any(|s| s == b"DEPLOY_BOOT_PASS"),
        "friendly import failed: {}",
        String::from_utf8_lossy(&output)
    );
    until(&mut c, b">>> ")?;
    c.write_all(b"\x04")?;
    until(&mut c, b"MPY: soft reboot\r\n")?;
    println!(
        "PASS: CLI-deployed package imports after friendly startup; /lib precedes frozen defaults; demo restart requested"
    );
    Ok(())
}

#[test]
fn rejects_application_shadowing_and_package_module_aliases() -> Result<()> {
    let mut disk = Disk::default();
    disk.files.insert("/probe.py".into(), b"user app".to_vec());
    let before = disk.files.clone();
    assert!(transaction::apply(&mut disk, modules("1", false), manifest(), false).is_err());
    assert_eq!(disk.files, before);
    let mut files = modules("1", false);
    files.insert("/lib/probe/__init__.py".into(), b"VALUE=2".to_vec());
    assert!(transaction::apply(&mut Disk::default(), files, manifest(), false).is_err());
    Ok(())
}
#[test]
fn corrupted_backup_and_unknown_transaction_files_are_preserved() -> Result<()> {
    let mut original = Disk::default();
    transaction::apply(&mut original, modules("1", true), manifest(), false)?;
    let mut staged = None;
    for fail in 1..80 {
        let mut disk = original.clone();
        disk.mutations = 0;
        disk.fail_at = Some(fail);
        let _ = transaction::apply(&mut disk, modules("2", false), manifest(), false);
        if disk.files.contains_key("/.weirdo-deploy/journal")
            && !disk.files.contains_key("/.weirdo-deploy/committed")
        {
            staged = Some(disk);
            break;
        }
    }
    let mut disk = staged.context("journal not reached")?;
    disk.fail_at = None;
    disk.files
        .insert("/.weirdo-deploy/b0".into(), b"corrupt".to_vec());
    let before = disk.files.clone();
    assert!(transaction::recover(&mut disk).is_err());
    assert_eq!(disk.files, before);
    let mut disk = Disk::default();
    disk.dirs.insert("/.weirdo-deploy".into());
    disk.files
        .insert("/.weirdo-deploy/my-file".into(), b"mine".to_vec());
    let before = disk.files.clone();
    assert!(transaction::recover(&mut disk).is_err());
    assert_eq!(disk.files, before);
    Ok(())
}

#[test]
fn missing_managed_file_can_be_reinstalled_without_manifest_change() -> Result<()> {
    let mut disk = Disk::default();
    transaction::apply(&mut disk, modules("1", false), manifest(), false)?;
    let old = disk.files[transaction::MANIFEST].clone();
    disk.files.remove("/lib/probe.py");
    assert_eq!(
        transaction::apply(&mut disk, modules("1", false), manifest(), false)?,
        1
    );
    assert_eq!(disk.files[transaction::MANIFEST], old);
    assert_eq!(disk.files["/lib/probe.py"], b"VALUE=1\n");
    Ok(())
}

/// Uses only generated fixtures under target/mpy-compatibility. Leaves v2
/// installed for a subsequent physical power-cycle check, then explicit cleanup.
#[test]
#[ignore = "requires updated MicroPython firmware and prepared .mpy fixtures"]
fn hardware_mpy_compatibility() -> Result<()> {
    use std::{fs as host, path::PathBuf, process::Command};
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = root.join("target/mpy-compatibility");
    let cli = root.join("target/release/weirdo");
    let deploy = |version: u8| -> Result<std::process::Output> {
        let output = Command::new(&cli)
            .current_dir(fixture.join(format!("v{version}")))
            .args(["--port", &port, "deploy", "--offline", "--no-restart"])
            .output()?;
        println!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output)
    };
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    let (old, _) = transaction::load_manifest(&mut r)?;
    let resume = std::env::var_os("WEIRDO_MPY_RESUME").is_some();
    ensure!(
        (old.packages.is_empty() && old.files.keys().all(|p| p == "/boot.py"))
            || (resume
                && old.packages.keys().all(|name| name == "Probe")
                && old.files.keys().all(|p| matches!(
                    p.as_str(),
                    "/boot.py"
                        | "/lib/weirdo_mpy_probe/__init__.mpy"
                        | "/lib/weirdo_mpy_probe/arithmetic.mpy"
                ))),
        "fixture requires an empty managed package set, or WEIRDO_MPY_RESUME for this probe only"
    );
    let saved = r.read("/weird-validation.txt")?;
    let finalizer = r.read("/finalizer.txt")?;
    println!("{}", r.exec("import sys\nassert len(sys.implementation)>3\nassert (sys.implementation[3]&255)==6\nassert sys.path.index('/lib')<sys.path.index('.frozen')\nprint('MPY_CAPABILITIES_OK',sys.implementation[3],sys.maxsize)\n")?);
    r.finish(false)?;
    drop(r);
    for version in [1, 2] {
        ensure!(
            deploy(version)?.status.success(),
            "CLI deployment v{version} failed"
        );
        let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
        ensure!(
            r.read("/lib/weirdo_mpy_probe/__init__.py")?.is_none(),
            "source file would invalidate bytecode-only test"
        );
        ensure!(
            r.read("/lib/weirdo_mpy_probe/arithmetic.py")?.is_none(),
            "source file would invalidate bytecode-only test"
        );
        println!("{}", r.exec(&format!("import weirdo_mpy_probe as p\nassert p.VERSION=={version}\nassert p.exercise()==42\nimport gc\ngc.collect()\nassert p.exercise()==42\nprint('MPY_IMPORT_OK',{version})\n"))?);
        r.finish(false)?;
        drop(r);
    }
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    let manifest_before = r.read(transaction::MANIFEST)?;
    let bytecode_before = r.read("/lib/weirdo_mpy_probe/__init__.mpy")?;
    r.finish(false)?;
    drop(r);
    let local = fixture.join("v2/lib/Probe/weirdo_mpy_probe/__init__.mpy");
    let valid = host::read(&local)?;
    for (name, index, value, error) in [
        ("version", 1, 5, "format version"),
        ("native", 2, 4, "native/architecture-specific"),
        ("integer width", 3, 63, "small-integer width"),
        ("magic", 0, b'X', "invalid .mpy header"),
    ] {
        let mut bad = valid.clone();
        bad[index] = value;
        host::write(&local, bad)?;
        let output = deploy(2);
        host::write(&local, &valid)?;
        let output = output?;
        ensure!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(error),
            "did not reject {name} mismatch"
        );
        let mut r = Repl::connect(Connection::open(&port, 115200)?)
            .with_context(|| format!("reattaching after rejected {name}"))?;
        ensure!(
            r.read(transaction::MANIFEST)
                .with_context(|| format!("reading manifest after rejected {name}"))?
                == manifest_before,
            "manifest changed after rejected {name}"
        );
        ensure!(
            r.read("/lib/weirdo_mpy_probe/__init__.mpy")? == bytecode_before,
            "bytecode changed after rejected {name}"
        );
        r.finish(false)?;
        drop(r);
        println!("PASS: {name} mismatch rejected before package writes");
    }
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    println!("{}", r.exec("import weirdo_mpy_probe as p\nassert p.VERSION==2 and p.exercise()==42\nprint('MPY_RESTART_IMPORT_OK')\n")?);
    ensure!(
        r.read("/weird-validation.txt")? == saved,
        "saved file changed"
    );
    ensure!(
        r.read("/finalizer.txt")? == finalizer,
        "finalizer file changed"
    );
    r.finish(true)?;
    println!(
        "PASS: bytecode-only CLI install/update, nested imports, closures, classes, exceptions, GC, soft reset, invalid-file refusal and saved-file preservation; v2 retained for cold boot"
    );
    Ok(())
}

#[test]
#[ignore = "run after physically power-cycling the board with the v2 .mpy fixture installed"]
fn hardware_mpy_after_power_cycle() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    println!("{}", r.exec("import weirdo_mpy_probe as p\nassert p.VERSION==2 and p.exercise()==42\nprint('MPY_POWER_CYCLE_IMPORT_OK')\n")?);
    ensure!(
        r.read("/lib/weirdo_mpy_probe/__init__.py")?.is_none(),
        "unexpected source fallback"
    );
    ensure!(
        r.read("/weird-validation.txt")?.as_deref()
            == Some("weird storage persistence\n".repeat(200).as_bytes()),
        "saved file changed"
    );
    r.finish(true)?;
    Ok(())
}

#[test]
#[ignore = "serial stress on installed MicroPython; interrupts then restarts the application, no file writes"]
fn hardware_raw_paste_stress() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    for round in 0..4 {
        for length in [31, 32, 127, 128, 255, 256, 511, 1024, 4096] {
            println!("raw-paste round {round}, payload {length}");
            let data: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
            let command = format!(
                "import gc\ngc.collect()\npacket={}\nassert len(packet)=={length}\nassert sum(packet)=={}\ndel packet\ngc.collect()\nprint('PASTE_OK')\n",
                super::fs::literal(&data),
                data.iter().map(|x| usize::from(*x)).sum::<usize>()
            );
            ensure!(
                r.exec(&command)?.trim() == "PASTE_OK",
                "payload roundtrip failed"
            );
        }
    }
    r.finish(true)?;
    Ok(())
}

// Stop between completed filesystem operations, after the first application
// replacement but before commit. This is not a power cut during NOR programming.
struct InterruptedDevice<'a, L> {
    repl: &'a mut Repl<L>,
    interrupted: bool,
}
impl<L: Link> Filesystem for InterruptedDevice<'_, L> {
    fn read(&mut self, p: &str) -> Result<Option<Vec<u8>>> {
        self.repl.read(p)
    }
    fn write(&mut self, p: &str, b: &[u8]) -> Result<()> {
        self.repl.write(p, b)
    }
    fn rename(&mut self, a: &str, b: &str) -> Result<()> {
        self.repl.rename(a, b)?;
        if b == "/lib/weirdo_recovery_probe.py" {
            self.interrupted = true;
            bail!("injected disconnect after application replacement");
        }
        Ok(())
    }
    fn remove(&mut self, p: &str) -> Result<()> {
        self.repl.remove(p)
    }
    fn mkdir(&mut self, p: &str) -> Result<()> {
        self.repl.mkdir(p)
    }
    fn list(&mut self, p: &str) -> Result<Vec<String>> {
        self.repl.list(p)
    }
    fn rmdir(&mut self, p: &str) -> Result<()> {
        self.repl.rmdir(p)
    }
}
fn recovery_modules(version: u8) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (
            "/lib/weirdo_recovery_probe.py".into(),
            format!("VERSION={version}\n").into_bytes(),
        ),
        (
            "/lib/weirdo_recovery_sibling.py".into(),
            format!("VERSION={version}\n").into_bytes(),
        ),
    ])
}
fn existing_modules(fs: &mut impl Filesystem, old: &Manifest) -> Result<BTreeMap<String, Vec<u8>>> {
    old.files
        .iter()
        .map(|(path, hash)| {
            let bytes = fs.read(path)?.context("missing managed file")?;
            ensure!(
                &transaction::hash(&bytes) == hash,
                "modified managed file: {path}"
            );
            Ok((path.clone(), bytes))
        })
        .collect()
}
fn same_packages(old: &Manifest) -> Manifest {
    Manifest {
        environment: old.environment.clone(),
        packages: old.packages.clone(),
        ..manifest()
    }
}
#[test]
#[ignore = "creates a known incomplete transaction; physically power-cycle before hardware_deploy_recovery_verify"]
fn hardware_deploy_recovery_prepare() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    ensure!(
        !transaction::recover(&mut r)?,
        "recovered an earlier transaction; inspect before retrying"
    );
    let (old, _) = transaction::load_manifest(&mut r)?;
    let mut desired = existing_modules(&mut r, &old)?;
    for path in recovery_modules(1).keys() {
        ensure!(
            !desired.contains_key(path),
            "recovery probe already installed: {path}"
        );
    }
    desired.extend(recovery_modules(1));
    transaction::apply(&mut r, desired.clone(), same_packages(&old), true)?;
    desired.extend(recovery_modules(2));
    let mut device = InterruptedDevice {
        repl: &mut r,
        interrupted: false,
    };
    let result = transaction::apply(&mut device, desired, same_packages(&old), true);
    ensure!(
        result.is_err() && device.interrupted,
        "did not reach controlled interruption"
    );
    ensure!(
        r.read("/.weirdo-deploy/journal")?.is_some(),
        "missing journal"
    );
    ensure!(
        r.read("/.weirdo-deploy/committed")?.is_none(),
        "unexpected commit"
    );
    ensure!(
        r.read("/lib/weirdo_recovery_probe.py")?.as_deref() == Some(b"VERSION=2\n"),
        "first replacement missing"
    );
    ensure!(
        r.read("/lib/weirdo_recovery_sibling.py")?.as_deref() == Some(b"VERSION=1\n"),
        "second replacement already occurred"
    );
    r.finish(false)?;
    println!(
        "PREPARED: durable journal with mixed v1/v2 probe files; power-cycle, then run recovery verification before importing either probe"
    );
    Ok(())
}
#[test]
#[ignore = "run after physical power cycle of hardware_deploy_recovery_prepare; restores and removes only managed probes"]
fn hardware_deploy_recovery_verify() -> Result<()> {
    use std::process::Command;
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(root.join("target/release/weirdo"))
        .current_dir(root.join("examples/micropython/multitouch"))
        .args([
            "--env",
            "q343-flash",
            "--port",
            &port,
            "deploy",
            "--recover",
            "--no-restart",
        ])
        .output()?;
    println!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(output.status.success(), "public recovery command failed");
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    for (path, bytes) in recovery_modules(1) {
        ensure!(
            r.read(&path)?.as_deref() == Some(bytes.as_slice()),
            "rollback mismatch: {path}"
        );
    }
    let (old, _) = transaction::load_manifest(&mut r)?;
    for (path, bytes) in recovery_modules(1) {
        ensure!(
            old.files.get(&path) == Some(&transaction::hash(&bytes)),
            "manifest mismatch: {path}"
        );
    }
    ensure!(
        !transaction::recover(&mut r)?,
        "recovery was not idempotent"
    );
    ensure!(
        r.read("/weird-validation.txt")?.as_deref()
            == Some("weird storage persistence\n".repeat(200).as_bytes()),
        "saved validation file changed"
    );
    ensure!(
        r.read("/finalizer.txt")?.as_deref() == Some(b"flushed on soft reset"),
        "saved finalizer file changed"
    );
    let mut desired = existing_modules(&mut r, &old)?;
    for path in recovery_modules(1).keys() {
        desired.remove(path);
    }
    transaction::apply(&mut r, desired, same_packages(&old), false)?;
    for path in recovery_modules(1).keys() {
        ensure!(r.read(path)?.is_none(), "probe cleanup failed");
    }
    r.finish(true)?;
    println!(
        "PASS: public CLI recovered durable interrupted deployment after physical power loss; both old files and manifest restored, saved files preserved, probes removed"
    );
    Ok(())
}

#[test]
#[ignore = "read-only startup timing diagnostic on the connected MicroPython board"]
fn hardware_mpy_startup_timing() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    for source in [
        "import sys\nprint(sys.implementation)\nprint(sys.path)\n",
        "import time\nt=time.ticks_ms()\nfrom weird import display as displays, touch as touches\nprint('IMPORT_MS',time.ticks_diff(time.ticks_ms(),t))\n",
        "t=time.ticks_ms()\ndisplay=displays.Display(0)\nprint('DISPLAY_MS',time.ticks_diff(time.ticks_ms(),t))\n",
        "t=time.ticks_ms()\ntouch=touches.Touch(0)\nprint('TOUCH_MS',time.ticks_diff(time.ticks_ms(),t))\n",
        "t=time.ticks_ms()\ndisplay.fill(31)\ndisplay.show()\nprint('DRAW_MS',time.ticks_diff(time.ticks_ms(),t))\n",
    ] {
        println!("{}", r.exec(source)?);
    }
    r.finish(true)?;
    Ok(())
}

#[test]
#[ignore = "requires the compiled v2 probe on the connected MicroPython board"]
fn hardware_mpy_reconnect_stress() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    for cycle in 0..8 {
        let mut r = Repl::connect(Connection::open(&port, 115200)?)
            .with_context(|| format!("connecting cycle {cycle}"))?;
        println!("{}", r.exec(&format!("import weirdo_mpy_probe as p\nimport gc\nassert p.VERSION==2 and p.exercise()==42\ngc.collect()\nassert p.exercise()==42\nprint('MPY_RECONNECT_OK',{cycle})\n"))?);
        // Reconnect immediately after the reset marker, while VM teardown /
        // mount / startup may still be clearing input. No arbitrary delay.
        r.finish(true)?;
    }
    Ok(())
}

/// Bounded, opt-in physical soak. Never removes pre-existing application files
/// or packages. On failure, leave the journal intact for explicit recovery.
#[test]
#[ignore = "long serial/flash soak; preserves existing packages and application files"]
fn hardware_deployment_soak() -> Result<()> {
    let rounds: usize = std::env::var("WEIRDO_SOAK_ROUNDS")
        .unwrap_or_else(|_| "30".into())
        .parse()?;
    ensure!((1..=1000).contains(&rounds), "rounds must be 1..=1000");
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let started = std::time::Instant::now();
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    transaction::recover(&mut r)?;
    let (original, _) = transaction::load_manifest(&mut r)?;
    let saved = existing_modules(&mut r, &original)?;
    let sentinel = r.read("/weird-validation.txt")?;
    let finalizer = r.read("/finalizer.txt")?;
    let probe = "/lib/weirdo_soak_probe.py";
    ensure!(
        !saved.contains_key(probe) && r.read(probe)?.is_none(),
        "soak probe already exists; inspect/recover it before retrying"
    );
    for round in 0..rounds {
        for version in [1, 2, 0] {
            println!(
                "SOAK round={round} version={version} elapsed_ms={}",
                started.elapsed().as_millis()
            );
            // Fragment the heap, collect cycles, and exercise varying raw-paste
            // boundaries before every journal operation sequence.
            r.exec("import gc\nfor n in range(4):\n a=[bytearray((i*37+n)%1024) for i in range(64)]\n a.append(a)\n del a\n gc.collect()\nprint('GC_OK')\n")?;
            let mut desired = saved.clone();
            if version != 0 {
                desired.insert(
                    probe.into(),
                    format!(
                        "VERSION={version}\nDATA={}\n",
                        "'abcdefgh'".repeat(32 + round % 32)
                    )
                    .into_bytes(),
                );
            }
            transaction::apply(&mut r, desired, same_packages(&original), false)
                .with_context(|| format!("soak round {round}, version {version}"))?;
            ensure!(
                !transaction::recover(&mut r)?,
                "transaction remained after success"
            );
            if version != 0 {
                let output = r.exec(&format!("import sys\nsys.modules.pop('weirdo_soak_probe',None)\nimport weirdo_soak_probe as p\nassert p.VERSION=={version}\nprint('IMPORT_OK')"))?;
                ensure!(output.trim() == "IMPORT_OK", "import failed");
            } else {
                ensure!(r.read(probe)?.is_none(), "probe not removed");
            }
            r.finish(true)?;
            drop(r);
            r = Repl::connect(Connection::open(&port, 115200)?)?;
        }
        ensure!(
            r.read("/weird-validation.txt")? == sentinel,
            "saved file changed"
        );
        ensure!(
            r.read("/finalizer.txt")? == finalizer,
            "finalized file changed"
        );
        ensure!(
            existing_modules(&mut r, &original)? == saved,
            "original package changed"
        );
    }
    r.finish(true)?;
    println!(
        "SOAK PASS rounds={rounds} deployments={} reconnects={} elapsed_ms={}",
        rounds * 3,
        rounds * 3,
        started.elapsed().as_millis()
    );
    Ok(())
}

#[test]
#[ignore = "physical GC timing; interrupts/restarts the application without file writes"]
fn hardware_gc_timing() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    for batches in [1, 4, 16, 64] {
        let source = format!(
            "import gc,time\nstart=time.ticks_ms()\nfor n in range({batches}):\n a=[bytearray((i*37+n)%1024) for i in range(64)]\n a.append(a)\n del a\n gc.collect()\nprint('GC_MS',time.ticks_diff(time.ticks_ms(),start),gc.mem_free())\n"
        );
        let start = std::time::Instant::now();
        let output = r.exec_timeout(&source, Duration::from_secs(120))?;
        ensure!(
            output.starts_with("GC_MS "),
            "unexpected response: {output}"
        );
        println!(
            "batches={batches} host_ms={} {}",
            start.elapsed().as_millis(),
            output.trim()
        );
    }
    r.finish(true)?;
    Ok(())
}

#[test]
#[ignore = "exercise public fs commands and temporary main.py on installed MicroPython; refuses existing probe paths"]
fn hardware_application_files() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let cli = root.join("target/debug/weirdo");
    let project = root.join("examples/micropython/multitouch");
    let temp = tempfile::tempdir()?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    for path in ["/main.py", "/weirdo-file-probe.bin", "/weirdo-main-ran.txt"] {
        ensure!(
            r.read(path)?.is_none(),
            "pre-existing {path}; refusing to replace user data"
        );
    }
    let sentinel = r.read("/weird-validation.txt")?;
    r.finish(false)?;
    drop(r);
    let run = |args: &[&str]| -> Result<bool> {
        let output = std::process::Command::new(&cli)
            .current_dir(&project)
            .args(["--env", "q343-flash", "--port", &port, "fs"])
            .args(args)
            .output()?;
        println!(
            "fs {args:?}: {}\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output.status.success())
    };
    let local = temp.path().join("data.bin");
    let download = temp.path().join("download.bin");
    let bytes: Vec<u8> = (0..1024).map(|n| (n % 256) as u8).collect();
    std::fs::write(&local, &bytes)?;
    ensure!(
        run(&["put", local.to_str().unwrap(), "/weirdo-file-probe.bin"])?,
        "upload failed"
    );
    ensure!(
        !run(&["put", local.to_str().unwrap(), "/weirdo-file-probe.bin"])?,
        "overwrite was not refused"
    );
    ensure!(
        run(&["get", "/weirdo-file-probe.bin", download.to_str().unwrap()])?,
        "download failed"
    );
    ensure!(
        std::fs::read(&download)? == bytes,
        "binary roundtrip mismatch"
    );
    ensure!(
        !run(&["get", "/weirdo-file-probe.bin", download.to_str().unwrap()])?,
        "local overwrite was not refused"
    );
    std::fs::write(&local, b"updated\x00\xff")?;
    ensure!(
        run(&[
            "put",
            local.to_str().unwrap(),
            "/weirdo-file-probe.bin",
            "--force"
        ])?,
        "update failed"
    );
    ensure!(
        run(&[
            "get",
            "/weirdo-file-probe.bin",
            download.to_str().unwrap(),
            "--force"
        ])?,
        "updated download failed"
    );
    ensure!(
        std::fs::read(&download)? == b"updated\x00\xff",
        "updated bytes differ"
    );
    ensure!(run(&["rm", "/weirdo-file-probe.bin"])?, "remove failed");
    std::fs::write(&local, b"with open('/weirdo-main-ran.txt','w') as f:\n f.write('application files work')\nprint('APPLICATION_FILE_MAIN_PASS')\n")?;
    ensure!(
        run(&["put", local.to_str().unwrap(), "/main.py", "--restart"])?,
        "main upload failed"
    );
    std::thread::sleep(Duration::from_secs(2));
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    ensure!(
        r.read("/weirdo-main-ran.txt")?.as_deref() == Some(b"application files work"),
        "filesystem main.py did not execute"
    );
    ensure!(
        r.read("/weird-validation.txt")? == sentinel,
        "saved file changed"
    );
    r.finish(false)?;
    drop(r);
    ensure!(
        run(&["rm", "/weirdo-main-ran.txt"])?,
        "marker cleanup failed"
    );
    ensure!(
        run(&["rm", "/main.py", "--restart"])?,
        "main cleanup failed"
    );
    println!(
        "APPLICATION_FILES_PASS: binary roundtrip, overwrite refusals, update, filesystem main.py, cleanup, saved file"
    );
    Ok(())
}

#[test]
#[ignore = "ABI-7 MicroPython graphics/timer hardware acceptance; leaves the friendly REPL"]
fn hardware_graphics_timers() -> Result<()> {
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    println!(
        "{}",
        r.exec("import sys,machine; print(sys.version); print('MACHINE_ADDRESS',id(machine))")?
    );
    for module in ["gc", "time", "machine", "weird", "framebuf"] {
        r.exec(&format!("import {module}"))
            .with_context(|| format!("importing {module}"))?;
    }
    let output = r.exec(
        r#"import framebuf,gc,time
from machine import Timer
from weird import display
s=display.Display(0)
b=bytearray(16*16*2)
f=framebuf.FrameBuffer(b,16,16,framebuf.RGB565)
f.fill(0x001f)
f.text('A',0,0,0xffff)
f.line(0,15,15,0,0x07e0)
f.scroll(1,0)
gc.collect()
s.blit_buffer(f,-2,-2,16,16)
s.show()
try:
 s.blit_buffer(b'xx',0,0,16,16)
 raise AssertionError('short input accepted')
except ValueError:
 pass
s.deinit()
s=display.Display(0)
s.deinit()
hits=[]
t=Timer(-1,period=20,mode=Timer.ONE_SHOT,callback=lambda t:hits.append(1))
gc.collect()
time.sleep_ms(100)
assert hits==[1]
time.sleep_ms(50)
assert hits==[1]
t.init(period=10,callback=lambda t:hits.append(2))
time.sleep_ms(100)
assert len(hits)>2
t.deinit()
n=len(hits)
time.sleep_ms(50)
assert len(hits)==n
print('GRAPHICS_TIMERS_PASS',n,gc.mem_free())
"#,
    )?;
    ensure!(output.contains("GRAPHICS_TIMERS_PASS"), "{output}");
    print!("{output}");
    // Raw soft reset must cancel even a still-active timer registration.
    // Do not print from the callback: stdout during raw-REPL protocol framing
    // is legal Python behavior but corrupts a host tool's response delimiters.
    r.exec("def old_timer(t):\n global stale_timer_seen\n stale_timer_seen=True\nt.init(period=1,callback=old_timer)")?;
    r.finish(false)?;
    drop(r);
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    let output = r.exec("import time; time.sleep_ms(100); assert 'stale_timer_seen' not in globals(); print('TIMER_RESET_PASS')")?;
    ensure!(output.trim() == "TIMER_RESET_PASS", "{output}");
    print!("{output}");
    r.finish(false)?;
    Ok(())
}

#[test]
#[ignore = "ABI-7 persistent MicroPython: deploy actual locked libraries, exercise touch/display/files, restore original packages"]
fn hardware_upstream_libraries() -> Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("docs/internal/development/runtime-probes/micropython-libraries");
    let (_, file) = weird_board_config::discover(&root)?;
    let (name, config) = file.select(Some("q343"))?;
    let deployment = foreign::deployment(&root, &name, &config, true)?;
    let mut r = Repl::connect(Connection::open(
        &std::env::var("WEIRDO_TEST_PORT")?,
        115200,
    )?)?;
    transaction::recover(&mut r)?;
    let (original, _) = transaction::load_manifest(&mut r)?;
    let saved = existing_modules(&mut r, &original)?;
    let sentinel = r.read("/weird-validation.txt")?;
    let finalizer = r.read("/finalizer.txt")?;
    let mut desired = saved.clone();
    for (path, bytes) in deployment.files {
        let path = format!("/lib/{path}");
        ensure!(
            !desired.contains_key(&path) && r.read(&path)?.is_none(),
            "pre-existing library {path}"
        );
        desired.insert(path, bytes);
    }
    let probe = "/lib/weirdo_library_probe.py";
    ensure!(
        !desired.contains_key(probe) && r.read(probe)?.is_none(),
        "pre-existing library probe"
    );
    ensure!(
        r.read("/weirdo-library-probe.txt")?.is_none(),
        "pre-existing data probe"
    );
    desired.insert(probe.into(), std::fs::read(root.join("src/main.py"))?);
    let mut metadata = same_packages(&original);
    for (name, package) in deployment.packages {
        ensure!(
            !metadata.packages.contains_key(&name),
            "pre-existing package {name}"
        );
        metadata.packages.insert(name, package);
    }
    transaction::apply(&mut r, desired, metadata, false)?;
    r.exec("import weirdo_library_probe as p")?;
    println!("LIBRARY_TEST_READY: touch with several fingers during the next 30 seconds");
    let output = r.exec_timeout(
        "import time\nend=time.ticks_add(time.ticks_ms(),30000)\nwhile time.ticks_diff(end,time.ticks_ms())>0:\n p.step()\n time.sleep_ms(5)\nassert len(p.counts.d)>0, 'no physical touch observed'\np.files()\np.close()\nprint('UPSTREAM_LIBRARIES_PASS',p.reports,len(p.counts.d))",
        Duration::from_secs(60),
    )?;
    print!("{output}");
    ensure!(
        output.contains("LIBRARY_FILES_PASS") && output.contains("UPSTREAM_LIBRARIES_PASS"),
        "{output}"
    );
    transaction::apply(&mut r, saved.clone(), same_packages(&original), false)?;
    ensure!(
        existing_modules(&mut r, &original)? == saved,
        "original packages changed"
    );
    ensure!(
        r.read("/weird-validation.txt")? == sentinel,
        "saved file changed"
    );
    ensure!(
        r.read("/finalizer.txt")? == finalizer,
        "finalized file changed"
    );
    ensure!(
        r.read(probe)?.is_none() && r.read("/weirdo-library-probe.txt")?.is_none(),
        "probe cleanup incomplete"
    );
    ensure!(
        !transaction::recover(&mut r)?,
        "transaction cleanup incomplete"
    );
    r.finish(true)?;
    println!("LIBRARY_CLEANUP_PASS: original packages and saved files preserved");
    Ok(())
}

#[test]
#[ignore = "ABI-7 persistent MicroPython: deliberate whole-chip resets; preserves application files"]
fn hardware_reset_services() -> Result<()> {
    fn boot(link: &mut Connection) -> Result<()> {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut output = Vec::new();
        while !output.ends_with(b"PSRAM ADOPT OK\r\n") {
            ensure!(output.len() < 65536, "excess reset output");
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            ensure!(!left.is_zero(), "no persistent startup after reset");
            let mut byte = [0];
            link.read_exact(&mut byte, left)?;
            output.push(byte[0]);
        }
        println!("{}", String::from_utf8_lossy(&output));
        ensure!(
            output
                .windows(b"NOR VERIFIED; EXEC".len())
                .any(|s| s == b"NOR VERIFIED; EXEC"),
            "missing verified NOR boot"
        );
        Ok(())
    }
    let port = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&port, 115200)?)?;
    let sentinel = r.read("/weird-validation.txt")?;
    let finalizer = r.read("/finalizer.txt")?;
    println!(
        "{}",
        r.exec("import machine; print('RESET_FLAGS_BEFORE',machine.reset_flags())")?
    );
    let mut link = r.into_link();
    // A whole-chip reset cannot return a normal raw-REPL response. Send it once
    // and observe the installed loader on the same serial descriptor.
    link.write_all(b"import machine; machine.reset()\x04")?;
    boot(&mut link)?;
    r = Repl::connect(link)?;
    let output = r.exec("import machine; flags=machine.reset_flags(); print('HARD_RESET_PASS',flags); assert flags & (1<<10)")?;
    print!("{output}");
    r.exec("w=machine.WDT(0,timeout=5000); w.feed()")?;
    link = r.into_link();
    // This resets only the VM. The hardware watchdog must continue running.
    r = Repl::connect(link)?;
    print!(
        "{}",
        r.exec("assert 'w' not in globals(); print('VM_RESET_WITH_WDT_PASS')")?
    );
    link = r.into_link();
    boot(&mut link)?;
    r = Repl::connect(link)?;
    print!("{}", r.exec("import machine; print('WDT_RESET_FLAGS',machine.reset_flags()); assert machine.reset_flags() & (1<<10)")?);
    ensure!(
        r.read("/weird-validation.txt")? == sentinel,
        "saved file changed"
    );
    ensure!(
        r.read("/finalizer.txt")? == finalizer,
        "finalized file changed"
    );
    r.finish(true)?;
    println!(
        "RESET_SERVICES_PASS: explicit reset, watchdog across VM reset, reset flags and saved files"
    );
    Ok(())
}

#[test]
#[ignore = "upload checked framebuffer RAM image and compare live/reset imports on one serial connection; requires ROM mode"]
fn hardware_ram_reset_identity() -> Result<()> {
    use crate::backends::{Loader, d121::D121};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/micropython/framebuffer")
        .canonicalize()?;
    let (root, file) = weird_board_config::discover(&path)?;
    let (name, config) = file.select(Some("q343"))?;
    let resolved = weird_board_config::resolve(&root, &config)?;
    let project = crate::project::Project {
        root,
        name,
        config,
        resolved,
    };
    let bytes = crate::foreign::prepare(
        &project,
        &crate::project::read_image(&path.join("target/weirdo/q343/application.wapp"))?,
    )?;
    let stage = crate::foreign::loader(&project)?;
    let mut link = Connection::open(&std::env::var("WEIRDO_TEST_PORT")?, 115200)?;
    let mut loader = D121::new(&mut link);
    if std::env::var_os("WEIRDO_TEST_WAIT_ROM").is_some() {
        println!("PORT OPEN: waiting up to 10 minutes for physical BOOT/RESET");
        let deadline = std::time::Instant::now() + Duration::from_secs(600);
        loop {
            match loader.connect(false) {
                Ok(()) => break,
                Err(error) if std::time::Instant::now() >= deadline => return Err(error),
                Err(_) => (), // Only listen for ROM beacons; no writes/mutations retried.
            }
        }
    } else {
        loader.connect(std::env::var_os("WEIRDO_TEST_INITIATE").is_some())?;
    }
    loader.run_ram(&stage)?;
    crate::foreign::upload(&mut *link.port, &bytes)?;
    let started = std::time::Instant::now();
    let mut startup = Vec::new();
    while !startup.ends_with(b">>> ") {
        ensure!(
            started.elapsed() < Duration::from_secs(60),
            "startup timeout"
        );
        let mut byte = [0];
        link.read_exact(&mut byte, Duration::from_secs(30))?;
        startup.push(byte[0]);
        ensure!(startup.len() < 65536, "excess startup output");
    }
    println!("STARTUP {}", String::from_utf8_lossy(&startup));
    let mut r = Repl::connect_live(link)?;
    let query = "import machine,framebuf; from machine import Timer; print(id(machine), Timer)";
    let identity = r.exec(query)?;
    println!("LIVE {identity}");
    let mut r = Repl::connect(r.into_link())?;
    ensure!(
        r.exec(query)? == identity,
        "image identity changed after VM reset"
    );
    println!("RESET {identity}");
    r.finish(false)?;
    drop(r);
    for attempt in 1..=5 {
        let mut r = Repl::connect(Connection::open(
            &std::env::var("WEIRDO_TEST_PORT")?,
            115200,
        )?)?;
        ensure!(
            r.exec(query)? == identity,
            "image identity changed after port reopen {attempt}"
        );
        println!("REOPEN {attempt} {identity}");
        r.finish(false)?;
    }
    Ok(())
}

#[test]
#[ignore = "serial modem-line diagnostic on installed MicroPython; may reset the chip, never writes flash"]
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn hardware_modem_line_policy() -> Result<()> {
    use rustix::termios::{ControlModes, OptionalActions, tcgetattr, tcsetattr};
    use serialport::SerialPort;
    use std::os::fd::{AsRawFd, BorrowedFd};
    let path = std::env::var("WEIRDO_TEST_PORT")?;
    let open = |dtr: Option<bool>, rts: Option<bool>| -> Result<Connection> {
        let mut builder = serialport::new(&path, 115200)
            .timeout(Duration::from_millis(100))
            .flow_control(serialport::FlowControl::None);
        if let Some(value) = dtr {
            builder = builder.dtr_on_open(value);
        }
        let mut port = builder.open_native()?;
        // SAFETY: the native port owns fd throughout this diagnostic scope.
        let fd = unsafe { BorrowedFd::borrow_raw(port.as_raw_fd()) };
        let mut settings = tcgetattr(fd)?;
        settings.control_modes.remove(ControlModes::HUPCL);
        tcsetattr(fd, OptionalActions::Now, &settings)?;
        port.set_baud_rate(115200)?;
        if let Some(value) = rts {
            port.write_request_to_send(value)?;
        }
        Ok(Connection {
            port: Box::new(port),
        })
    };
    for (name, dtr, rts) in [
        ("preserve", None, None),
        ("dtr-high-rts-low", Some(true), Some(false)),
        ("both-low", Some(false), Some(false)),
    ] {
        let result = (|| -> Result<String> {
            let mut r = Repl::connect_live(open(dtr, rts)?)?;
            r.exec("weirdo_session_nonce=987654; print('NONCE_SET')")?;
            r.finish(false)?;
            drop(r);
            let mut r = Repl::connect_live(open(dtr, rts)?)?;
            let result = r.exec("print('NONCE',weirdo_session_nonce)");
            r.finish(false)?;
            result
        })();
        println!("POLICY {name}: {result:?}");
    }
    let mut r = Repl::connect(Connection::open(&path, 115200)?)?;
    r.finish(true)?;
    Ok(())
}

#[test]
#[ignore = "installed MicroPython serial-session preservation; no file or firmware writes"]
fn hardware_serial_session_preserved() -> Result<()> {
    let path = std::env::var("WEIRDO_TEST_PORT")?;
    let mut r = Repl::connect(Connection::open(&path, 115200)?)?;
    r.exec("weirdo_session_nonce=987654")?;
    r.finish(false)?;
    drop(r);
    for attempt in 1..=10 {
        let mut r = Repl::connect_live(Connection::open(&path, 115200)?)?;
        ensure!(
            r.exec("print(weirdo_session_nonce)")?.trim() == "987654",
            "session changed on reopen {attempt}"
        );
        println!("SESSION_PRESERVED {attempt}");
        r.finish(false)?;
    }
    let mut r = Repl::connect_live(Connection::open(&path, 115200)?)?;
    r.finish(true)?;
    Ok(())
}

#[test]
#[ignore = "control-byte recovery from the dedicated timer-output probe; no Python command or file mutation"]
fn hardware_timer_console_recover() -> Result<()> {
    let mut link = Connection::open(&std::env::var("WEIRDO_TEST_PORT")?, 115200)?;
    link.write_all(b"\r\x03\x03\x01")?;
    std::thread::sleep(Duration::from_millis(200));
    link.write_all(b"\x04")?;
    std::thread::sleep(Duration::from_millis(200));
    let mut r = Repl::connect(link)?;
    println!(
        "{}",
        r.exec("import framebuf; from machine import Timer; print('TIMER_CONSOLE_RECOVERED')")?
    );
    r.finish(false)?;
    Ok(())
}
