use crate::{Memory, Resolved, pin};
use anyhow::Result;
use std::fmt::Write;

fn pin_expr(p: &str) -> Result<String> {
    let (bank, n) = pin(p)?;
    Ok(format!("hal::chip::gpio::Port::{bank}, {n}"))
}
pub fn board_source(r: &Resolved, identity: bool) -> Result<String> {
    r.validate()?;
    if crate::ch32::is_chip(&r.board.chip) {
        return crate::ch32::board_source(r, identity);
    }
    if crate::ag32::is_chip(&r.board.chip) {
        return crate::ag32::board_source(r, identity);
    }
    let b = &r.board;
    let uart = b.uart();
    let mut s = format!(
        "pub const MODEL: &str = {:?};\npub const CHIP: &str = {:?};\npub const PSRAM_BYTES: usize = {};\npub const CONSOLE_BAUD: u32 = {};\n",
        b.id,
        b.chip,
        b.psram_bytes(),
        b.console.baud
    );
    if identity {
        writeln!(
            s,
            "pub const BOARD_FINGERPRINT: [u8; 32] = {:?};\n#[unsafe(no_mangle)]\npub static D121_BOARD_FINGERPRINT: [u8; 32] = BOARD_FINGERPRINT;",
            r.fingerprint()?
        )?;
        let bytes = r.identity()?;
        writeln!(
            s,
            "#[used]\n#[unsafe(link_section = \".weirdo.board\")]\nstatic BOARD_IDENTITY: [u8; {}] = {:?};",
            bytes.len(),
            bytes
        )?;
    }
    writeln!(s, "pub const CONSOLE_UART: usize = {uart};")?;
    writeln!(s, "pub const NOR_ATTACHED: bool = {};", b.nor.is_some())?;
    writeln!(
        s,
        "pub const FILESYSTEM_PARTITION: Option<(u32,u32)> = {:?};",
        r.flash
            .as_ref()
            .and_then(|f| f.filesystem.as_ref())
            .map(|f| (f.offset, f.size))
    )?;
    if let Some(flash) = &r.flash {
        writeln!(
            s,
            "pub const APPLICATION_OFFSET:u32={};\npub const APPLICATION_CAPACITY:u32={};\npub const APPLICATION_FINGERPRINT:[u8;32]={:?};",
            flash.application.offset,
            flash.application.size,
            r.application().fingerprint()?
        )?;
    }
    s.push_str("#[cfg(all(target_arch=\"riscv32\",target_os=\"none\"))]\nmod hardware {\nuse weird_hal as hal;\n");
    if r.boot == "d121-spi-nor" {
        let button = b.boot_button.as_ref().unwrap();
        writeln!(
            s,
            "#[used]\n#[unsafe(link_section=\".weirdo.board\")]\nstatic RECOVERY:[u8;{}]={:?};\n#[unsafe(no_mangle)]\nextern \"C\" fn d121_board_pre_init() {{\n// SAFETY: called only by startup before peripherals or interrupts are initialized.\nunsafe {{hal::chip::boot::check_button({},{});}}\n}}",
            crate::RECOVERY_MAGIC.len(),
            crate::RECOVERY_MAGIC,
            pin_expr(&button.pin)?,
            button.active_high
        )?;
    }
    writeln!(s, "pub type Console = hal::chip::uart::Uart<{uart}>;")?;
    s.push_str("pub struct Peripherals { pub clocks: Option<hal::chip::clocks::Instance>, pub configured_clocks: Option<hal::chip::clocks::Clocks>, pub watchdog:hal::chip::watchdog::Instance, pub adc:hal::chip::analog::AdcInstance, pub pwm:hal::chip::analog::PwmInstance, pub spi1:hal::chip::spi::Instance, pub qspi: hal::chip::qspi::Instance, pub pins: hal::chip::gpio::Pins, pub psram: hal::chip::psram::Instance, pub display: hal::chip::display::Instance,\n");
    writeln!(s, "pub console: hal::chip::uart::Instance<{uart}>,")?;
    for n in 0..4 {
        if n != uart {
            writeln!(s, "pub uart{n}: hal::chip::uart::Instance<{n}>,")?;
        }
    }
    for n in 0..2 {
        let name = if b.touch.as_ref().is_some_and(|t| t.bus == format!("i2c{n}")) {
            "touch_bus".to_owned()
        } else {
            format!("i2c{n}")
        };
        writeln!(s, "pub {name}: hal::chip::i2c::Instance<{n}>,")?;
    }
    s.push_str(
        "}\npub fn init() -> Option<Peripherals> { let p=hal::chip::init()?; Some(Peripherals {",
    );
    if b.clocks.cpu_hz.is_some() {
        s.push_str("clocks:None,configured_clocks:Some(p.clocks.apply(CPU_PLAN)),");
    } else {
        s.push_str("clocks:Some(p.clocks),configured_clocks:None,");
    }
    s.push_str("watchdog:p.watchdog,adc:p.adc,pwm:p.pwm,spi1:p.spi1,qspi:p.qspi,pins:p.pins,psram:p.psram,display:p.display,\n");
    writeln!(s, "console:p.uart{uart},")?;
    for n in 0..4 {
        if n != uart {
            writeln!(s, "uart{n}:p.uart{n},")?;
        }
    }
    for n in 0..2 {
        let name = if b.touch.as_ref().is_some_and(|t| t.bus == format!("i2c{n}")) {
            "touch_bus".to_owned()
        } else {
            format!("i2c{n}")
        };
        writeln!(s, "{name}:p.i2c{n},")?;
    }
    s.push_str("}) }\n");
    // Separate remaining UART tokens without changing the board's console role.
    // This is useful for any application that lends controllers to another layer.
    s.push_str("pub struct AvailableUarts {\n");
    for n in 0..4 {
        writeln!(s, "pub uart{n}:Option<hal::chip::uart::Instance<{n}>>,")?;
    }
    s.push_str("}\npub struct ApplicationPeripherals { pub clocks:Option<hal::chip::clocks::Instance>, pub configured_clocks:Option<hal::chip::clocks::Clocks>, pub watchdog:hal::chip::watchdog::Instance, pub adc:hal::chip::analog::AdcInstance, pub pwm:hal::chip::analog::PwmInstance, pub spi1:hal::chip::spi::Instance, pub qspi:hal::chip::qspi::Instance, pub pins:hal::chip::gpio::Pins, pub psram:hal::chip::psram::Instance, pub display:hal::chip::display::Instance,\n");
    writeln!(s, "pub console:hal::chip::uart::Instance<{uart}>,")?;
    for n in 0..2 {
        writeln!(s, "pub i2c{n}:Option<hal::chip::i2c::Instance<{n}>>,")?;
    }
    s.push_str("}\nimpl Peripherals { pub fn split_uarts(self)->(ApplicationPeripherals,AvailableUarts) {(ApplicationPeripherals {clocks:self.clocks,configured_clocks:self.configured_clocks,watchdog:self.watchdog,adc:self.adc,pwm:self.pwm,spi1:self.spi1,qspi:self.qspi,pins:self.pins,psram:self.psram,display:self.display,console:self.console,");
    for n in 0..2 {
        let name = if b.touch.as_ref().is_some_and(|t| t.bus == format!("i2c{n}")) {
            "touch_bus".to_owned()
        } else {
            format!("i2c{n}")
        };
        write!(s, "i2c{n}:Some(self.{name}),")?;
    }
    s.push_str("},AvailableUarts {");
    for n in 0..4 {
        if n == uart {
            write!(s, "uart{n}:None,")?;
        } else {
            write!(s, "uart{n}:Some(self.uart{n}),")?;
        }
    }
    s.push_str("})}}\n");
    if let Some(touch) = &b.touch {
        let n = &touch.bus[3..];
        writeln!(
            s,
            "impl ApplicationPeripherals {{ pub fn take_touch_bus(&mut self)->Option<hal::chip::i2c::Instance<{n}>> {{self.i2c{n}.take()}} }}"
        )?;
    }
    // ROM downloads always use UART0, independently of the application console.
    // Consume the allocator so the returned UART and pads cannot be aliased.
    writeln!(
        s,
        "pub struct DownloadResources {{ pub uart:hal::chip::uart::Instance<0>, pub pins:hal::chip::gpio::Pins, pub psram:hal::chip::psram::Instance }}\nimpl Peripherals {{ pub fn into_download(self)->DownloadResources {{ DownloadResources {{ uart:self.{},pins:self.pins,psram:self.psram }} }} }}",
        if uart == 0 { "console" } else { "uart0" }
    )?;
    if let Some(hz) = b.clocks.cpu_hz {
        writeln!(
            s,
            "const CPU_PLAN:hal::chip::clock_config::CpuPlan=match hal::chip::clock_config::cpu_plan({hz}){{Some(p)=>p,None=>panic!(\"invalid CPU plan\")}};"
        )?;
    }
    writeln!(
        s,
        "/// Initialize, train, and zero PSRAM under the HAL SRAM runtime.\n/// Full memory tests are explicit via Psram::test_and_clear. Foreign runtimes\n/// use the chip driver unsafe initializer with their own residency guarantees.\npub fn psram(instance:hal::chip::psram::Instance,progress:impl FnMut(hal::chip::psram::Progress))->Result<hal::chip::psram::Psram,hal::chip::psram::Error>{{instance.initialize_from_runtime({},progress)}}",
        b.psram.max_clock_hz
    )?;
    if !b.psram.regions.is_empty() {
        s.push_str("pub struct MemoryRegions {\n");
        for name in b.psram.regions.keys() {
            writeln!(s, "pub {name}:hal::chip::psram::Region,")?;
        }
        s.push_str("pub remaining:hal::chip::psram::Region,}\npub fn memory_regions(memory:hal::chip::psram::Psram)->MemoryRegions {let rest=memory.into_region();\n");
        let mut regions: Vec<_> = b.psram.regions.iter().collect();
        regions.sort_by_key(|(_, r)| r.offset);
        let mut end = 0;
        for (name, r) in regions {
            writeln!(
                s,
                "let (_,rest)=rest.split_at_words({}).unwrap_or_else(|_|panic!(\"region gap\"));let ({name},rest)=rest.split_at_words({}).unwrap_or_else(|_|panic!(\"region size\"));",
                (r.offset - end) / 2,
                r.size / 2
            )?;
            end = r.offset + r.size;
        }
        s.push_str("MemoryRegions{remaining:rest,");
        for name in b.psram.regions.keys() {
            write!(s, "{name},")?;
        }
        s.push_str("}}\n");
    }
    writeln!(
        s,
        r#"
/// Configure the console once. Use `try_console` to recover on errors.
pub fn console(uart: hal::chip::uart::Instance<{uart}>, pins: &mut hal::chip::gpio::Pins, baud: u32)
    -> Option<Result<Console, hal::chip::uart::Error>> {{
    Some(hal::chip::uart::Uart::new(uart, pins.take({tx})?, pins.take({rx})?, baud))
}}
/// A rejected configuration releases its reservations and returns the UART.
pub fn try_console(uart: hal::chip::uart::Instance<{uart}>, pins: &mut hal::chip::gpio::Pins, baud: u32)
    -> Result<Console, (hal::chip::uart::Error, hal::chip::uart::Instance<{uart}>)> {{
    let Some([tx, rx]) = pins.take_many([({tx}), ({rx})]) else {{
        return Err((hal::chip::uart::Error::Pins, uart));
    }};
    hal::chip::uart::Uart::try_new(uart, tx, rx, baud).map_err(|(error, uart, tx, rx)| {{
        pins.release(tx); pins.release(rx); (error, uart)
    }})
}}
"#,
        tx = pin_expr(&b.console.tx)?,
        rx = pin_expr(&b.console.rx)?
    )?;
    s.push_str("pub mod pins {\n");
    if !b.pins.is_empty() {
        s.push_str("use super::hal;\n");
    }
    for (name, p) in &b.pins {
        writeln!(
            s,
            "pub const {}: (hal::chip::gpio::Port, u8) = ({});\npub const {}_ACTIVE_HIGH: bool = {};",
            name.to_uppercase(),
            pin_expr(&p.pin)?,
            name.to_uppercase(),
            p.active_high
        )?;
    }
    s.push_str("}\npub mod buses {\n");
    if !b.buses.is_empty() {
        s.push_str("use super::hal;\n");
    }
    for (name, bus) in &b.buses {
        let n = &name[3..];
        writeln!(
            s,
            r#"
pub fn {name}(instance: hal::chip::i2c::Instance<{n}>, pins: &mut hal::chip::gpio::Pins)
    -> Option<Result<hal::chip::i2c::I2c<{n}>,hal::chip::i2c::Error>> {{
    Some(try_{name}(instance, pins).map_err(|(error, _)| error))
}}
/// A rejected configuration releases its reservations and returns the controller.
pub fn try_{name}(instance: hal::chip::i2c::Instance<{n}>, pins: &mut hal::chip::gpio::Pins)
    -> Result<hal::chip::i2c::I2c<{n}>, (hal::chip::i2c::Error, hal::chip::i2c::Instance<{n}>)> {{
    let Some([scl, sda]) = pins.take_many([({scl}), ({sda})]) else {{
        return Err((hal::chip::i2c::Error::InvalidPins, instance));
    }};
    hal::chip::i2c::I2c::try_new(instance, scl, sda).map_err(|(error, instance, scl, sda)| {{
        pins.release(scl); pins.release(sda); (error, instance)
    }})
}}
"#,
            scl = pin_expr(&bus.scl)?,
            sda = pin_expr(&bus.sda)?
        )?;
    }
    s.push_str("}\n");
    if let Some(d) = &b.display {
        let words = u32::from(d.stride_words) * u32::from(d.height);
        if b.psram.regions.is_empty() {
            writeln!(
                s,
                "pub fn display_memory(memory:hal::chip::psram::Psram)->(hal::chip::psram::Region,hal::chip::psram::Region,hal::chip::psram::Region) {{let (front,rest)=memory.into_region().split_at_words({words}).unwrap_or_else(|_|panic!(\"front buffer\"));let (back,rest)=rest.split_at_words({words}).unwrap_or_else(|_|panic!(\"back buffer\"));(front,back,rest)}}"
            )?;
        } else if ["frame_front", "frame_back"].iter().all(|name| {
            b.psram
                .regions
                .get(*name)
                .is_some_and(|r| r.size >= words * 2)
        }) {
            s.push_str("pub fn display_memory(memory:hal::chip::psram::Psram)->(hal::chip::psram::Region,hal::chip::psram::Region,hal::chip::psram::Region) {let r=memory_regions(memory);(r.frame_front,r.frame_back,r.remaining)}\n");
        }
    }
    if let Some(d) = &b.display {
        let timing = format!(
            "pub const TIMING: Timing = Timing {{ width: {}, height: {}, stride_words: {}, pixel_clock_hz: {}, hfront: {}, hback: {}, hsync: {}, vfront: {}, vback: {}, vsync: {}, hsync_high: {}, vsync_high: {} }};",
            d.width,
            d.height,
            d.stride_words,
            d.pixel_clock_hz,
            d.hfront,
            d.hback,
            d.hsync,
            d.vfront,
            d.vback,
            d.vsync,
            d.hsync_high,
            d.vsync_high
        );
        let (route, pin_count, route_pin) = match d.route.as_str() {
            "rgb565-low" => ("Rgb565Low", 20, "next + 8"),
            "rgb888" => ("Rgb888", 28, "next"),
            _ => ("Rgb565High", 20, "if next < 16 { next } else { next + 8 }"),
        };
        s.push_str("pub mod display {\n");
        write!(
            s,
            include_str!("../templates/display.rs"),
            timing = timing,
            phase = d.clock_phase,
            backlight = pin_expr(&d.backlight)?,
            off_level = if d.backlight_active_high {
                "Low"
            } else {
                "High"
            },
            pin_count = pin_count,
            route_pin = route_pin,
            route = route,
        )?;
        writeln!(
            s,
            "\npub struct Backlight(gpio::Output);\nimpl hal::embedded_hal::digital::ErrorType for Backlight {{ type Error = core::convert::Infallible; }}\nimpl hal::embedded_hal::digital::OutputPin for Backlight {{ fn set_low(&mut self) -> Result<(),Self::Error> {{ hal::embedded_hal::digital::OutputPin::{}(&mut self.0) }} fn set_high(&mut self) -> Result<(),Self::Error> {{ hal::embedded_hal::digital::OutputPin::{}(&mut self.0) }} }}",
            if d.backlight_active_high {
                "set_low"
            } else {
                "set_high"
            },
            if d.backlight_active_high {
                "set_high"
            } else {
                "set_low"
            }
        )?;
        s.push_str("}\n");
    }
    if let Some(t) = &b.touch {
        let bus = &b.buses[&t.bus];
        let (width, height) = b.touch_bounds()?;
        s.push_str("pub mod touch {\n");
        write!(
            s,
            include_str!("../templates/touch.rs"),
            address = t.address,
            width = width,
            height = height,
            bus = &t.bus[3..],
            scl = pin_expr(&bus.scl)?,
            sda = pin_expr(&bus.sda)?,
            reset = pin_expr(&t.reset)?,
            interrupt = pin_expr(&t.interrupt)?,
            address_level = if t.address == 0x14 { "High" } else { "Low" },
        )?;
        s.push_str("\n}\n");
    }
    s.push_str(
        "}\n#[cfg(all(target_arch=\"riscv32\",target_os=\"none\"))]\npub use hardware::*;\n",
    );
    Ok(s)
}
pub fn linker(memory: &Memory) -> Result<String> {
    memory.validate()?;
    Ok(format!(
        include_str!("../templates/link.x"),
        stack_size = memory.stack_size,
        heap_size = memory.heap_size,
    ))
}

/// Preserve application section placement while enforcing the ROM ABI and the
/// configured memory budget. Custom scripts must define these runtime symbols.
pub fn resolved_linker(r: &Resolved) -> Result<String> {
    r.validate()?;
    if crate::ch32::is_chip(&r.board.chip) {
        return crate::ch32::memory_x(r);
    }
    if crate::ag32::is_chip(&r.board.chip) {
        return crate::ag32::linker(r);
    }
    let mut script = if let Some(script) = &r.linker_script {
        format!(
            r#"{script}
PROVIDE(d121_board_pre_init = d121_default_pre_init);
ASSERT(_start == 0x30043100, "D121 entry must be 0x30043100")
ASSERT(__stack_top == 0x30048000, "D121 stack top must be 0x30048000")
ASSERT(__stack_bottom == {stack}, "Stack differs from board configuration")
ASSERT(__heap_end - __heap_start == {heap}, "Heap differs from board configuration")
ASSERT((__heap_start & 15) == 0, "Heap alignment must be 16")
ASSERT(__bss_start >= __image_end && __bss_start >= 0x30043100 && __bss_end >= __bss_start && __bss_end <= __heap_start, "Invalid BSS/heap order")
ASSERT(__heap_end <= __stack_bottom, "Heap overlaps stack")
ASSERT(__image_end + 272 <= __stack_bottom, "Image overlaps stack")
"#,
            stack = r.memory.stack_bottom(),
            heap = r.memory.heap_size
        )
    } else {
        linker(&r.memory)?
    };
    if r.boot == "d121-spi-nor" {
        // A retained identity marker alone cannot prove that startup has a
        // recovery implementation. Reject the empty SRAM fallback at link time.
        script.push_str("\nASSERT(d121_board_pre_init != d121_default_pre_init, \"Persistent boot requires an early BOOT recovery implementation\")\n");
    }
    Ok(script)
}
