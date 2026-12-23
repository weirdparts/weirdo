//! Physical MicroPython console acceptance. No firmware upload operations.
//! Filesystem formatting is available only through the explicit destructive flag.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use std::{
    fs::File,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    port: String,
    #[arg(long)]
    log: PathBuf,
    /// Wait for persistent loader startup before testing the REPL.
    #[arg(long)]
    wait_boot: bool,
    /// Read configured storage geometry and two blocks. Never erases or programs.
    #[arg(long)]
    storage_read_only: bool,
    /// Destructive: format only the configured filesystem partition, then test it.
    #[arg(long, conflicts_with_all = ["storage_read_only", "storage_verify"])]
    storage_format: bool,
    /// Verify the file written by --storage-format, without changing it.
    #[arg(long, conflicts_with = "storage_read_only")]
    storage_verify: bool,
    /// Finish by soft-resetting into the demo instead of leaving it interrupted.
    #[arg(long)]
    resume_demo: bool,
    /// Check the ABI-6 peripheral types, scheduler and arbitrary-precision VM.
    #[arg(long)]
    peripheral_bindings: bool,
}

struct Console {
    port: Box<dyn serialport::SerialPort>,
    log: File,
    received: Vec<u8>,
}

fn open_port(name: &str) -> Result<Box<dyn serialport::SerialPort>> {
    weirdo::serial_port::open(name, 115200).context("opening MicroPython console")
}

impl Console {
    fn wait_boot(mut self, name: &str) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(600);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now()).as_secs();
            ensure!(remaining > 0, "no persistent boot observed before deadline");
            let result = self
                .expect(b"NOR VERIFIED; EXEC", remaining)
                .and_then(|()| self.expect(b"PSRAM ADOPT OK", 15));
            match result {
                Ok(()) => return Ok(self),
                Err(error)
                    if matches!(
                        error
                            .downcast_ref::<std::io::Error>()
                            .map(std::io::Error::kind),
                        Some(
                            std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::NotConnected
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::UnexpectedEof
                        )
                    ) =>
                {
                    eprintln!("USB connection lost while waiting for boot: {error}; reconnecting");
                    let Self { port, log, .. } = self;
                    drop(port);
                    let port = loop {
                        ensure!(
                            Instant::now() < deadline,
                            "USB did not reconnect before boot deadline"
                        );
                        if let Ok(port) = open_port(name) {
                            break port;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    };
                    self = Self {
                        port,
                        log,
                        received: Vec::new(),
                    };
                    // This retry is receive-only. Never replay REPL commands or
                    // filesystem operations after losing a live protocol session.
                }
                Err(error) => return Err(error),
            }
        }
    }
    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.port.write_all(bytes)?;
        self.port.flush()?;
        Ok(())
    }
    fn expect(&mut self, expected: &[u8], seconds: u64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            if let Some(start) = self
                .received
                .windows(expected.len())
                .position(|w| w == expected)
            {
                self.received.drain(..start + expected.len());
                return Ok(());
            }
            let mut bytes = [0; 1024];
            match self.port.read(&mut bytes) {
                Ok(0) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "serial port disconnected",
                    )
                    .into());
                }
                Ok(n) => {
                    self.log.write_all(&bytes[..n])?;
                    std::io::stdout().write_all(&bytes[..n])?;
                    std::io::stdout().flush()?;
                    self.received.extend_from_slice(&bytes[..n]);
                    ensure!(
                        self.received.len() < 1024 * 1024,
                        "excess output waiting for {:?}",
                        String::from_utf8_lossy(expected)
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "timeout waiting for {:?}",
                String::from_utf8_lossy(expected)
            ),
        )
        .into())
    }
    fn command(&mut self, code: &str, output: &[u8]) -> Result<()> {
        self.send(code.as_bytes())?;
        self.send(b"\r")?;
        self.expect(output, 10)
    }
    fn interrupt(&mut self) -> Result<()> {
        self.send(b"\x03")?;
        self.expect(b"\r\n>>> ", 5)
    }
    fn synchronize(&mut self) -> Result<()> {
        // A VM restart can clear input after the first interrupt arrives.
        // Retry connection-control bytes only, never Python commands or writes.
        // The public CLI already follows this policy; keep this independent
        // acceptance tool usable when attached immediately after soft reset.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            self.send(b"\r\x03\x03\x02")?;
            match self.expect(b"\r\n>>> ", 1) {
                Ok(()) => return Ok(()),
                Err(error)
                    if Instant::now() < deadline
                        && error
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) =>
                {
                    eprintln!("Waiting for REPL; retrying connection-control bytes");
                }
                Err(error) => return Err(error),
            }
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let log = File::options()
        .write(true)
        .create_new(true)
        .open(args.log)?;
    let port = open_port(&args.port)?;
    // Allow the USB bridge's line configuration to settle before transmitting.
    // Immediate TX after open produced a receive error on the cold Q343 test.
    std::thread::sleep(Duration::from_millis(200));
    let mut c = Console {
        port,
        log,
        received: Vec::new(),
    };
    if args.wait_boot {
        println!("Waiting for RESET without BOOT.");
        c = c.wait_boot(&args.port)?;
        // PSRAM adoption precedes VM/console initialization. Ctrl-C sent here
        // can be discarded while the runtime establishes its input buffer.
        std::thread::sleep(Duration::from_secs(3));
    }
    // Stop the frozen application, then verify expression evaluation and GC.
    c.send(b"\x02")?; // recover if an earlier checker left the raw REPL active
    c.synchronize()?;
    c.command("print('REPL' + '_OK', 6 * 7)", b"REPL_OK 42\r\n>>> ")?;
    // A host reconnect/break may produce a receive error. It must not kill the
    // interpreter. This deliberately damages input, never the persistent image.
    c.port.set_break()?;
    std::thread::sleep(Duration::from_millis(50));
    c.port.clear_break()?;
    // Leave an idle-high interval before the next start bit. USB completion of
    // clear_break does not establish that the physical TX line has settled.
    std::thread::sleep(Duration::from_millis(200));
    c.synchronize()?;
    c.command("print('BREAK' + '_OK')", b"BREAK_OK\r\n>>> ")?;
    if args.peripheral_bindings {
        c.command("from machine import Pin, UART, I2C, SPI, SoftSPI, ADC, PWM; assert hasattr(Pin, 'irq'); assert (1<<80)+7-(1<<80)==7; print('PERIPHERAL_TYPES' + '_OK')", b"PERIPHERAL_TYPES_OK\r\n>>> ")?;
        c.command("import micropython; scheduled=[]; micropython.schedule(lambda x: scheduled.append(x), 42)", b"\r\n>>> ")?;
        c.command(
            "assert scheduled == [42]; print('SCHEDULER' + '_OK')",
            b"SCHEDULER_OK\r\n>>> ",
        )?;
    }
    c.command("import gc; x = [list(range(64)) for _ in range(48)]; gc.collect(); print('GC' + '_OK', len(x)); del x; gc.collect()", b"GC_OK 48\r\n>>> ")?;
    // Pure VM work, native sleep and the compatibility sleep all must yield to
    // Ctrl-C. Wait for a marker proving execution started before interrupting.
    for code in [
        "print('LOOP' + '_START'); exec('while True: pass')",
        "import time; print('LOOP' + '_START'); time.sleep_ms(60000)",
    ] {
        c.command(code, b"LOOP_START\r\n")?;
        c.interrupt()?;
    }
    c.command(
        "print('LOOP' + '_START'); exec('while True: pass')",
        b"LOOP_START\r\n",
    )?;
    c.send(b"print('QUEUED' + '_OK')\r\x03")?;
    c.expect(b"QUEUED_OK\r\n>>> ", 5)?;
    c.command(
        "print('LOOP' + '_START'); exec('while True: pass')",
        b"LOOP_START\r\n",
    )?;
    let mut overflow = vec![b'x'; 384];
    overflow.push(3);
    c.send(&overflow)?;
    c.expect(b"KeyboardInterrupt", 5)?;
    c.expect(b"\r\n>>> ", 5)?;
    // Cancel the partial line left by the deliberately overflowing sender.
    c.interrupt()?;
    // Input can arrive in the same read as a later interrupt. Ordinary bytes
    // must survive polling, and disabled interrupts must remain ordinary input.
    c.command("print(input('INPUT:'))", b"INPUT:")?;
    c.send(b"buffered text\r")?;
    c.expect(b"buffered text\r\n>>> ", 5)?;
    c.command("import micropython; micropython.kbd_intr(4); print('ALT' + '_START'); exec('while True: pass')", b"ALT_START\r\n")?;
    c.send(b"\x04")?;
    c.expect(b"KeyboardInterrupt", 5)?;
    c.expect(b"\r\n>>> ", 5)?;
    // Standard raw REPL plus raw soft reset. main.py must not run in this mode.
    c.send(b"\x01")?;
    c.expect(b"raw REPL; CTRL-B to exit\r\n>", 5)?;
    c.send(b"\x04")?;
    c.expect(b"soft reboot\r\n", 5)?;
    c.expect(b"raw REPL; CTRL-B to exit\r\n>", 5)?;
    c.send(b"print('RAW' + '_OK', 7 * 8)\x04")?;
    c.expect(b"OKRAW_OK 56\r\n\x04\x04>", 5)?;
    c.send(b"\x02")?;
    c.expect(b"\r\n>>> ", 5)?;
    for _ in 0..3 {
        c.send(b"\x04")?;
        c.expect(b"MPY: soft reboot\r\n", 5)?;
        // Filesystem boot.py and two framebuffer clears precede the loop.
        // Do not interrupt imports before the display/touch globals exist.
        std::thread::sleep(Duration::from_secs(3));
        c.interrupt()?;
        c.command(
            "print('DISPLAY' + '_OK', display.size())",
            b"DISPLAY_OK (480, 272)\r\n>>> ",
        )?;
    }
    c.command(
        "from weird import board; import gc; d = display; t = touch; print('OBJECTS' + '_OPEN')",
        b"OBJECTS_OPEN\r\n>>> ",
    )?;
    c.command("assert len(board.displays()) == 1; assert len(board.touches()) == 1; gc.collect(); assert d.size() == (480, 272); print('OWNERS' + '_OK')", b"OWNERS_OK\r\n>>> ")?;
    // Keep the hardware checker usable for the ABI-3 baseline during migration.
    // The native VM tests separately enforce the current constructors and IDs.
    c.command("import weird; d.deinit(); d = board.display() if hasattr(board, 'display') else weird.display.Display(0); t.deinit(); t = board.touch() if hasattr(board, 'touch') else weird.touch.Touch(0); print('DEVICES' + '_OK', d.size())", b"DEVICES_OK (480, 272)\r\n>>> ")?;
    if args.storage_read_only {
        c.command("from weird.storage import Flash; f = Flash(); print('STORAGE' + '_OPEN', f.ioctl(4, 0), f.ioctl(5, 0))", b"STORAGE_OPEN 3520 4096\r\n>>> ")?;
        c.command(
            "b = bytearray(32); f.readblocks(0, b, 0); print('STORAGE' + '_FIRST', list(b))",
            b"\r\n>>> ",
        )?;
        c.command(
            "f.readblocks(f.ioctl(4, 0) - 1, b, 4064); print('STORAGE' + '_LAST', list(b))",
            b"\r\n>>> ",
        )?;
        c.command(
            "f.deinit(); f = Flash(); f.deinit(); print('STORAGE' + '_OK')",
            b"STORAGE_OK\r\n>>> ",
        )?;
    }
    if args.storage_format {
        c.command("from weird.storage import Flash; import vfs; f = Flash(); print('FORMAT' + '_READY', f.ioctl(4, 0))", b"FORMAT_READY 3520\r\n>>> ")?;
        c.command(
            "vfs.VfsLfs2.mkfs(f); vfs.mount(vfs.VfsLfs2(f), '/'); print('FORMAT' + '_OK')",
            b"FORMAT_OK\r\n>>> ",
        )?;
        c.command("import os; out = open('/weird-validation.txt', 'w'); out.write('weird storage persistence\\n' * 200); out.close(); print('WRITE' + '_OK')", b"WRITE_OK\r\n>>> ")?;
        c.command("out = open('/weird_probe.py', 'w'); out.write('answer = 42\\n'); out.close(); import weird_probe; assert weird_probe.answer == 42; print('IMPORT' + '_OK')", b"IMPORT_OK\r\n>>> ")?;
        c.command("out = open('/boot.py', 'w'); out.write('boot_marker = 41\\n'); out.close(); print('BOOTFILE' + '_OK')", b"BOOTFILE_OK\r\n>>> ")?;
        c.command("out = open('/main.py', 'w'); out.write(\"assert boot_marker == 41\\nprint('FILESYSTEM_START_OK')\\n\"); out.close(); print('MAINFILE' + '_OK')", b"MAINFILE_OK\r\n>>> ")?;
        // Leave a file open: finalizers must flush it before revoking Flash.
        c.command("unclosed = open('/finalizer.txt', 'w'); unclosed.write('flushed on soft reset'); print('FINALIZER' + '_READY')", b"FINALIZER_READY\r\n>>> ")?;
        c.send(b"\x04")?;
        c.expect(b"FILESYSTEM_START_OK\r\n", 10)?;
        c.expect(b"\r\n>>> ", 5)?;
        c.command("assert open('/finalizer.txt').read() == 'flushed on soft reset'; print('FINALIZER' + '_OK')", b"FINALIZER_OK\r\n>>> ")?;
        c.send(b"\x01")?;
        c.expect(b"raw REPL; CTRL-B to exit\r\n>", 5)?;
        c.send(b"\x04")?;
        c.expect(b"soft reboot\r\n", 5)?;
        c.expect(b"raw REPL; CTRL-B to exit\r\n>", 5)?;
        c.send(b"assert 'boot_marker' not in globals(); print('FILESYSTEM_RAW_OK')\x04")?;
        c.expect(b"OKFILESYSTEM_RAW_OK\r\n\x04\x04>", 5)?;
        c.send(b"\x02")?;
        c.expect(b"\r\n>>> ", 5)?;
        c.command("import os; os.remove('/boot.py'); os.remove('/main.py'); os.remove('/weird_probe.py'); print('CLEANUP' + '_OK')", b"CLEANUP_OK\r\n>>> ")?;
    }
    if args.storage_format || args.storage_verify {
        c.command("checkfile = open('/weird-validation.txt'); assert checkfile.read() == 'weird storage persistence\\n' * 200; checkfile.close(); print('PERSISTENCE' + '_OK')", b"PERSISTENCE_OK\r\n>>> ")?;
    }
    if args.resume_demo {
        c.send(b"\x04")?;
        c.expect(b"MPY: soft reboot\r\n", 5)?;
    }
    c.log.sync_all()?;
    println!(
        "PASS: interrupt, input, GC, raw REPL and repeated soft reset; {}",
        if args.resume_demo {
            "requested demo restart"
        } else {
            "left at friendly REPL"
        }
    );
    Ok(())
}
