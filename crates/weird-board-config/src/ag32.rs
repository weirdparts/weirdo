//! AGM AG32VF303KCU6 configuration.
//!
//! SWD and Diretta USB boot layouts. USB applications never occupy the
//! loader's code, its private FPGA image, or the commit record.
use crate::{Board, Memory, Resolved};
use anyhow::{Result, bail, ensure};
use std::{collections::BTreeSet, fmt::Write};

/// Exact supported AG32 part; also the Cargo feature.
pub const CHIPS: &[&str] = &["ag32vf303kcu6"];
pub const TARGET: &str = "riscv32imac-unknown-none-elf";
pub const SRAM_START: u32 = 0x2000_0000;
pub const SRAM_SIZE: u32 = 128 * 1024;
pub const DIAGNOSTIC_ADDRESS: u32 = 0x2000_1000;
pub const FABRIC_STAGE: u32 = 0x2000_2000;
pub const BOOT: &str = "ag32-dap-sram";
/// Run in place from main flash; written and recovered over SWD.
pub const BOOT_FLASH: &str = "ag32-flash";
pub const RECOVERY: &str = "swd";
pub const FLASH_START: u32 = 0x8000_0000;
pub const FLASH_SIZE: u32 = 256 * 1024;
pub const FLASH_SECTOR: u32 = 4096;
/// Where a program in flash keeps its fabric image.
pub const FABRIC_FLASH: u32 = 0x8001_0000;
/// The diagnostic mailbox; a flash program's data starts above it.
const MAILBOX_END: u32 = DIAGNOSTIC_ADDRESS + 0x40;

/// The application stores a compressed FPGA image in its first slot and
/// runs code in the second. Both are verified by the installed v1 loader.
pub const BOOT_USB_PACKED: &str = "ag32-usb-packed";
pub const BOOT_USB: &str = "ag32-usb";
pub const BOOT_USB_SRAM: &str = "ag32-usb-sram";
pub const BOOT_LOADER: &str = "ag32-usb-loader";
pub const LOADER_FABRIC: u32 = FLASH_START + 16 * 1024;
const IMAGE_SLOT: u32 = crate::fabric::IMAGE_BYTES.next_multiple_of(FLASH_SECTOR);
pub const USB_APP: u32 = LOADER_FABRIC + IMAGE_SLOT;
pub const USB_FABRIC: u32 = FLASH_START + FLASH_SIZE - IMAGE_SLOT;
pub const USB_RECORD: u32 = USB_FABRIC - FLASH_SECTOR;
// USB DMA, loader globals and stack must survive an entire SRAM download.
const LOADER_RAM: u32 = (FABRIC_STAGE + crate::fabric::IMAGE_BYTES).next_multiple_of(4096);

/// The ROM clears low SRAM on reset. Reserve a 16-byte aligned mailbox
/// above the stack for the Diretta loader and its USB applications only.
pub const USB_MAILBOX: u32 = SRAM_START + SRAM_SIZE - 16;

pub fn stack_top(boot: &str) -> u32 {
    match boot {
        BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM | BOOT_LOADER => USB_MAILBOX,
        _ => SRAM_START + SRAM_SIZE,
    }
}

pub fn in_flash(boot: &str) -> bool {
    matches!(boot, BOOT_FLASH | BOOT_USB | BOOT_USB_PACKED | BOOT_LOADER)
}

pub fn application_start(r: &Resolved) -> u32 {
    if matches!(r.boot.as_str(), BOOT_USB | BOOT_USB_PACKED) {
        USB_APP
    } else {
        FLASH_START
    }
}

pub fn data_start(r: &Resolved) -> u32 {
    if r.boot == BOOT_LOADER {
        LOADER_RAM
    } else {
        MAILBOX_END
    }
}

/// Bytes of flash the program itself may fill.
pub fn application_size(r: &Resolved) -> u32 {
    if r.boot == BOOT_LOADER {
        LOADER_FABRIC - FLASH_START
    } else if matches!(r.boot.as_str(), BOOT_USB | BOOT_USB_PACKED) {
        USB_RECORD - USB_APP
    } else if r.fabric.is_some() {
        FABRIC_FLASH - FLASH_START
    } else {
        FLASH_SIZE
    }
}

/// First SRAM address of a flash program's data.
pub fn flash_data_start() -> u32 {
    MAILBOX_END
}

/// AG32VF303KCU6 QFN-32 bonded GPIO names.
pub(crate) const QFN32_PINS: &[&str] = &[
    "IO1", "IO5", "IO7", "IO8", "IO9", "IO10", "IO11", "IO12", "IO13", "IO14", "IO18", "IO19",
    "IO26", "IO27", "IO28", "IO29", "IO31",
];

/// Debug and reset pads are reserved by the hardware wiring even though the
/// probe normally leaves them released.
const RESERVED_PINS: &[&str] = &["JTMS", "JTCK", "NRST"];

pub fn is_chip(chip: &str) -> bool {
    CHIPS.contains(&chip)
}

fn validate_pin(name: &str) -> Result<()> {
    ensure!(
        QFN32_PINS.contains(&name),
        "unsupported AG32VF303KCU6 package pin {name}"
    );
    Ok(())
}

pub fn validate_board(b: &Board) -> Result<()> {
    ensure!(
        b.schema == 1 && crate::identifier(&b.id),
        "invalid board schema or id"
    );
    ensure!(
        is_chip(&b.chip),
        "unsupported AG32 chip {}; expected ag32vf303kcu6",
        b.chip
    );
    ensure!(
        b.recovery.as_deref() == Some(RECOVERY),
        "AG32 support requires recovery = 'swd'"
    );
    ensure!(
        b.console.peripheral == "none",
        "the AG32 console is a `uart0` fabric core of the project; set console.peripheral = 'none'"
    );
    ensure!(
        b.psram == crate::Psram::default()
            && b.nor.is_none()
            && b.display.is_none()
            && b.touch.is_none()
            && b.usb.is_none()
            && b.usb_pd.is_none()
            && b.pioc.is_none()
            && b.option_bytes.is_none()
            && b.buses.is_empty()
            && b.spi.is_empty(),
        "AG32 external memory, display, touch, USB, I2C and SPI are not implemented"
    );
    ensure!(
        b.boot_button.is_none(),
        "AG32 BOOT0/BOOT1 are not probe-controlled; do not declare a boot button"
    );
    ensure!(
        b.upload.vid.is_none() && b.upload.pid.is_none(),
        "AG32 upload VID and PID are fixed by the USB loader"
    );
    ensure!(
        b.upload
            .reset
            .as_deref()
            .is_none_or(|reset| reset == RECOVERY),
        "AG32 upload.reset must be 'swd'"
    );
    let mut used: BTreeSet<String> = RESERVED_PINS.iter().map(|p| (*p).to_owned()).collect();
    for (role, p) in &b.pins {
        ensure!(
            crate::identifier(role)
                && !role.contains('-')
                && role.as_bytes()[0].is_ascii_lowercase(),
            "pin roles must be lowercase Rust identifiers: {role}"
        );
        validate_pin(&p.pin)?;
        ensure!(
            used.insert(p.pin.clone()),
            "AG32 pin {} is reserved or assigned twice",
            p.pin
        );
    }
    Ok(())
}

/// What the circuit connects for Arduino and MicroPython.
pub fn runtime_connections(r: &Resolved) -> Result<Vec<[u32; 6]>> {
    ensure!(
        matches!(r.boot.as_str(), BOOT_USB | BOOT_USB_PACKED) && r.runtime == "none",
        "This runtime needs the saved USB slot. Use weirdo flash"
    );
    let fabric = r
        .fabric
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing Diretta fabric"))?;
    crate::fabric::connections(fabric)
}

/// Linker symbols that give MicroPython's `machine` module the drivers for
/// what the circuit connects, and no others. See `runtimes/micropython/pin.c`.
pub fn python_links(r: &Resolved) -> Result<Vec<String>> {
    let kinds: BTreeSet<u32> = runtime_connections(r)?
        .iter()
        .map(|c| c[0] & 0xff)
        .collect();
    let links: [(&str, &str, &[u32]); 10] = [
        ("machine_irq", "pin_irq_obj", &[0, 1]),
        ("irq_poll", "pin_irq_poll", &[0, 1]),
        ("irq_reset", "pin_irq_reset", &[0, 1]),
        ("irq_detach", "pin_irq_detach", &[0, 1]),
        ("machine_uart", "uart_type", &[2]),
        ("machine_spi", "hardware_spi_type", &[3]),
        ("machine_i2c", "i2c_type", &[4]),
        ("machine_pwm", "pwm_type", &[5, 6]),
        ("machine_adc", "adc_type", &[7]),
        ("machine_can", "can_type", &[8]),
    ];
    Ok(links
        .iter()
        .map(|(name, driver, wanted)| {
            let driver = if wanted.iter().any(|kind| kinds.contains(kind)) {
                driver
            } else if name.starts_with("irq") {
                "irq_missing"
            } else {
                "machine_missing"
            };
            format!("weird_{name}=weird_{driver}")
        })
        .collect())
}

pub fn validate_resolved(r: &Resolved) -> Result<()> {
    require_supported_boot(&r.boot)?;
    if matches!(
        r.boot.as_str(),
        BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM | BOOT_LOADER
    ) {
        ensure!(
            r.board == Board::parse(crate::DIRETTA)?,
            "the USB loader is specific to Diretta"
        );
    }
    if r.boot == BOOT_USB_PACKED {
        ensure!(
            r.memory.stack_size >= 16384,
            "Diretta MicroPython needs a 16 KiB stack"
        );
        runtime_connections(r)?;
    }
    if r.boot == BOOT_LOADER {
        ensure!(
            r.fabric.as_ref().is_some_and(|f| f.cores.len() == 1
                && f.cores.get("usb").and_then(|c| c.core.as_deref()) == Some("usb0")
                && f.clock_mhz == Some(20)
                && f.pll_input.is_none()),
            "the Diretta loader requires its dedicated 20 MHz USB fabric"
        );
    }
    ensure!(
        r.runtime == "none" || (r.runtime == "embassy" && r.boot == BOOT_USB && r.fabric.is_some()),
        "Embassy on Diretta needs a saved program with a circuit. Use weirdo flash, because a RAM program only has 8 KiB"
    );
    ensure!(
        r.flash.is_none(),
        "AG32 has a fixed memory layout for each boot mode"
    );
    ensure!(
        r.linker_script.is_none(),
        "custom AG32 linker scripts are not supported; the memory layout is fixed"
    );
    ensure!(
        (1024..=32768).contains(&r.memory.stack_size) && r.memory.stack_size.is_multiple_of(16),
        "AG32 stack_size must be 1024..32768 bytes, aligned to 16"
    );
    ensure!(
        r.memory.heap_size == 0,
        "AG32 heap allocation is not implemented"
    );
    if let Some(fabric) = &r.fabric {
        fabric.validate()?;
        // The host stages the fabric image in SRAM under the stack.
        ensure!(
            in_flash(&r.boot)
                || stack_top(&r.boot) - r.memory.stack_size
                    >= FABRIC_STAGE + crate::fabric::IMAGE_BYTES,
            "AG32 stack_size must be at most {} bytes with a fabric image staged in SRAM",
            (stack_top(&r.boot) - FABRIC_STAGE - crate::fabric::IMAGE_BYTES) & !15
        );
    }
    Ok(())
}

/// MicroPython's drivers that don't fit in the second slot with the
/// interpreter, and go in the first one with the project's files.
fn near_drivers(r: &Resolved) -> Result<Vec<&'static str>> {
    // What the interpreter leaves free with the browser's linker, in bytes, less
    // a margin. The desktop's leaves 800 more.
    const ROOM: u32 = 4500;
    const CAPTURE: u32 = 700;
    // Measured bytes that always stay with the interpreter, bytes that can
    // move, and the kinds of connection that need the driver.
    const DRIVERS: [(&str, u32, u32, &[u32]); 6] = [
        ("uart", 1680, 920, &[2]),
        ("spi", 80, 1900, &[3]),
        ("i2c", 580, 2500, &[4]),
        ("pwm", 1070, 1480, &[5, 6]),
        ("adc", 250, 520, &[7]),
        ("can", 790, 1660, &[8]),
    ];
    let connections = runtime_connections(r)?;
    let used: Vec<_> = DRIVERS
        .iter()
        .filter(|(.., kinds)| connections.iter().any(|c| kinds.contains(&(c[0] & 0xff))))
        .collect();
    let capture = r.fabric.as_ref().is_some_and(|f| f.capture.is_some());
    let fixed = used.iter().map(|(_, stays, ..)| stays).sum::<u32>();
    let room = ROOM.saturating_sub(fixed + if capture { CAPTURE } else { 0 });
    // Bit n puts driver n with the interpreter. Fill that slot first.
    let size = |far: u32| -> u32 {
        let far = used.iter().enumerate().filter(|(n, _)| far >> n & 1 != 0);
        far.map(|(_, (_, _, moves, _))| moves).sum()
    };
    let far = (0..1 << used.len())
        .filter(|&far| size(far) <= room)
        .max_by_key(|&far| size(far))
        .unwrap_or_default();
    let near = used.iter().enumerate().filter(|(n, _)| far >> n & 1 == 0);
    Ok(near.map(|(_, (name, ..))| *name).collect())
}

/// Program in main flash, data and BSS in SRAM above the diagnostic mailbox,
/// stack at the top of SRAM. `.eh_frame` only stays in the file, where a
/// debugger finds the callers of a function with it.
fn flash_linker(r: &Resolved) -> Result<String> {
    let top = stack_top(&r.boot);
    let start = application_start(r);
    let ram = data_start(r);
    let (segment, region, code, extra) = if r.boot == BOOT_USB_PACKED {
        let near: String = near_drivers(r)?
            .iter()
            .map(|name| format!(" *(.text.weird_driver_{name})"))
            .collect();
        (
            " vm PT_LOAD;",
            format!(
                "  VM (rx) : ORIGIN = {USB_FABRIC:#x}, LENGTH = {:#x}\n",
                crate::fabric::IMAGE_BYTES
            ),
            near,
            "  .vm : { *(.text*) *(.usb_service) . = ALIGN(4); } > VM :vm\n",
        )
    } else {
        ("", "".into(), "*(.text*) *(.usb_service)".to_owned(), "")
    };
    Ok(format!(
        "ENTRY(_start)\nPHDRS {{ text PT_LOAD; data PT_LOAD; bss PT_LOAD;{segment} }}\nMEMORY {{\n{region}  FLASH (rx) : ORIGIN = {start:#x}, LENGTH = {:#x}\n  SRAM (rwx) : ORIGIN = {ram:#x}, LENGTH = {:#x}\n}}\nSECTIONS {{\n  .text : {{ KEEP(*(.text.start)) KEEP(*(.weirdo.board)) {code} *(.rodata*) *(.srodata*) . = ALIGN(4); PROVIDE_HIDDEN(__preinit_array_start = .); KEEP(*(.preinit_array)) PROVIDE_HIDDEN(__preinit_array_end = .); PROVIDE_HIDDEN(__init_array_start = .); KEEP(*(SORT(.init_array.*))) KEEP(*(.init_array)) PROVIDE_HIDDEN(__init_array_end = .); }} > FLASH :text\n{extra}  .data : {{ __data_start = .; *(.data*) *(.sdata*) *(.got*) . = ALIGN(4); __data_end = .; }} > SRAM AT > FLASH :data\n  __data_load_start = LOADADDR(.data);\n  .bss (NOLOAD) : {{ __bss_start = .; *(.bss*) *(.sbss*) *(COMMON) . = ALIGN(4); __bss_end = .; }} > SRAM :bss\n  .eh_frame 0 (INFO) : {{ KEEP(*(.eh_frame .eh_frame.*)) }}\n  /DISCARD/ : {{ *(.eh_frame_hdr) }}\n  __global_pointer$ = MIN(__data_start + 0x800, MAX(__data_start + 0x800, __bss_end - 0x800));\n  __stack_top = {top:#x};\n  __stack_bottom = __stack_top - {};\n}}\n{HOOKS}ASSERT(_start == {start:#x}, \"AG32 entry must be the flash base\")\nASSERT(__bss_end <= __stack_bottom, \"AG32 BSS overlaps the stack\")\n",
        application_size(r),
        top - ram,
        r.memory.stack_size
    ))
}

/// What the runtime calls on a trap and when USB is up. The debugger in
/// `weird-hal-agm` takes their place with [`DEBUG_SYMBOLS`].
const HOOKS: &str =
    "PROVIDE(__trap_entry = ag32_trap_entry);\nPROVIDE(__debug_ready = ag32_return);\n";

/// Linker arguments that put the debugger in a program.
pub const DEBUG_SYMBOLS: [&str; 2] = [
    "--defsym=__trap_entry=weird_debug_entry",
    "--defsym=__debug_ready=weird_debug_ready",
];

/// The memory layout of the selected boot method.
pub fn linker(r: &Resolved) -> Result<String> {
    if in_flash(&r.boot) {
        validate_resolved(r)?;
        return flash_linker(r);
    }
    sram_linker(&r.memory, stack_top(&r.boot))
}

/// Fixed debugger-loaded SRAM image. Code sits below the diagnostic mailbox,
/// the USB service, constants and initialised data between it and the staged fabric, and
/// zeroed data above that image; the stack starts at the top of SRAM.
fn sram_linker(memory: &Memory, top: u32) -> Result<String> {
    ensure!(
        (1024..=16384).contains(&memory.stack_size) && memory.stack_size.is_multiple_of(16),
        "AG32 stack_size must be 1024..16384 bytes, aligned to 16"
    );
    ensure!(
        memory.heap_size == 0,
        "AG32 heap allocation is not implemented"
    );
    let high = (FABRIC_STAGE + crate::fabric::IMAGE_BYTES).next_multiple_of(16);
    Ok(format!(
        "ENTRY(_start)\nMEMORY {{\n  CODE (rx) : ORIGIN = {SRAM_START:#x}, LENGTH = {:#x}\n  DATA (rwx) : ORIGIN = {MAILBOX_END:#x}, LENGTH = {:#x}\n  HIGH (rw) : ORIGIN = {high:#x}, LENGTH = {:#x}\n}}\nSECTIONS {{\n  .text : {{ KEEP(*(.text.start)) KEEP(*(.weirdo.board)) *(.text*) . = ALIGN(4); }} > CODE\n  .usb_service : {{ *(.usb_service) . = ALIGN(4); }} > DATA\n  .rodata : {{ *(.rodata*) *(.srodata*) . = ALIGN(4); }} > DATA\n  .data : {{ __data_start = .; *(.data*) *(.sdata*) . = ALIGN(4); __data_end = .; }} > DATA\n  __data_load_start = LOADADDR(.data);\n  .bss (NOLOAD) : {{ __bss_start = .; *(.bss*) *(.sbss*) *(COMMON) . = ALIGN(4); __bss_end = .; }} > HIGH\n  .eh_frame 0 (INFO) : {{ KEEP(*(.eh_frame .eh_frame.*)) }}\n  /DISCARD/ : {{ *(.eh_frame_hdr) }}\n  __global_pointer$ = __data_start + 0x800;\n  __stack_top = {top:#x};\n  __stack_bottom = __stack_top - {};\n}}\n{HOOKS}ASSERT(_start == {SRAM_START:#x}, \"AG32 entry must be the SRAM base\")\nASSERT(__bss_end <= __stack_bottom, \"AG32 BSS overlaps the stack\")\n",
        DIAGNOSTIC_ADDRESS - SRAM_START,
        FABRIC_STAGE - MAILBOX_END,
        top - high,
        memory.stack_size
    ))
}

pub fn board_source(r: &Resolved, identity: bool) -> Result<String> {
    let mut s = format!(
        "pub const MODEL: &str = {:?};\npub const CHIP: &str = {:?};\n",
        r.board.id, r.board.chip
    );
    if identity {
        let bytes = r.identity()?;
        writeln!(
            s,
            "#[used]\n#[unsafe(link_section = \".weirdo.board\")]\nstatic BOARD_IDENTITY: [u8; {}] = {:?};",
            bytes.len(),
            bytes
        )?;
    }
    if let (Ok(connections), Some(fabric)) = (runtime_connections(r), &r.fabric) {
        writeln!(
            s,
            "pub const CONNECTIONS: &[[u32; 6]] = &{connections:?};\npub fn runtime_usb(_fabric: Fabric) -> Option<weird_hal::chip::usb::UsbSerial> {{ {} }}",
            crate::fabric::usb_core(fabric)
                .map_or("None".to_owned(), |name| format!("Some(_fabric.{name})"))
        )?;
    }
    match &r.fabric {
        Some(fabric) => s.push_str(&crate::fabric::board_source_for_boot(
            fabric,
            match r.boot.as_str() {
                BOOT_FLASH => Some(FABRIC_FLASH),
                BOOT_LOADER => Some(LOADER_FABRIC),
                BOOT_USB => Some(USB_FABRIC),
                BOOT_USB_PACKED => None,
                _ => Some(FABRIC_STAGE),
            },
            r.board.console.baud,
            matches!(r.boot.as_str(), BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM),
        )?),
        None => s.push_str(
            "pub fn init() -> weird_hal::chip::Peripherals { weird_hal::chip::init() }\n",
        ),
    }
    Ok(s)
}

/// Reject a board declaring any unsupported behavior before hardware access.
pub fn require_supported_boot(boot: &str) -> Result<()> {
    if !in_flash(boot) && !matches!(boot, BOOT | BOOT_USB_SRAM) {
        bail!("AG32 requires boot = '{BOOT}', '{BOOT_FLASH}', '{BOOT_USB_SRAM}' or '{BOOT_USB}'");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diretta_usb_slots_do_not_overlap_the_loader() {
        let mut r = Resolved {
            board: Board::parse(crate::DIRETTA).unwrap(),
            boot: BOOT_USB.into(),
            runtime: "none".into(),
            memory: Memory::default(),
            flash: None,
            linker_script: None,
            fabric: Some(toml::from_str("[cores.usb]\ncore = \"usb0\"").unwrap()),
        };
        for boot in [BOOT, BOOT_FLASH, BOOT_USB, BOOT_USB_SRAM, BOOT_LOADER] {
            let mut variant = r.clone();
            variant.boot = boot.into();
            variant.fabric.as_mut().unwrap().clock_mhz = Some(20);
            let top = if matches!(
                boot,
                BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM | BOOT_LOADER
            ) {
                0x2001_fff0
            } else {
                0x2002_0000
            };
            assert!(
                linker(&variant)
                    .unwrap()
                    .contains(&format!("__stack_top = {top:#x};"))
            );
            assert_eq!(
                board_source(&variant, true)
                    .unwrap()
                    .contains(".with_loader_reset()"),
                matches!(boot, BOOT_USB | BOOT_USB_PACKED | BOOT_USB_SRAM),
                "{boot}"
            );
        }
        let app = linker(&r).unwrap();
        assert!(app.contains("ORIGIN = 0x8001d000, LENGTH = 0x9000"));
        assert!(
            board_source(&r, true)
                .unwrap()
                .contains("0x80027000 as *const")
        );
        let id = r.identity().unwrap();
        r.boot = BOOT_USB_SRAM.into();
        assert!(r.verify_identity(&id).is_err());
        assert!(
            board_source(&r, true)
                .unwrap()
                .contains("0x20002000 as *const")
        );
        r.boot = BOOT_LOADER.into();
        assert!(r.validate().is_err());
        r.fabric.as_mut().unwrap().clock_mhz = Some(20);
        let loader = linker(&r).unwrap();
        assert!(loader.contains("ORIGIN = 0x80000000, LENGTH = 0x4000"));
        assert!(loader.contains("ORIGIN = 0x2001b000, LENGTH = 0x4ff0"));
        assert!(
            board_source(&r, true)
                .unwrap()
                .contains("0x80004000 as *const")
        );
        assert_eq!(USB_RECORD + FLASH_SECTOR, USB_FABRIC);
        assert_eq!(USB_FABRIC + IMAGE_SLOT, FLASH_START + FLASH_SIZE);
        r.board.id = "custom".into();
        for mode in [BOOT_USB, BOOT_USB_SRAM, BOOT_LOADER] {
            r.boot = mode.into();
            assert!(r.validate().is_err());
        }
    }
}
