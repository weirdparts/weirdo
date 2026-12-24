use super::*;

/// What a CAN controller starts at.
const CAN_BITRATE: u32 = 125_000;

/// Where each core with registers answers on the processor's bus.
pub fn addresses(fabric: &Fabric) -> Result<Vec<(String, u32)>> {
    Ok(instances(fabric)?
        .iter()
        .filter(|i| i.handle != Handle::Capture)
        .filter_map(|i| Some((i.name.to_owned(), BUS_BASE + i.slot? as u32 * CORE_SPAN)))
        .collect())
}

/// Whether a core uses one of the pins the debug port holds until released.
pub fn uses_jtag_pins(fabric: &Fabric) -> Result<bool> {
    Ok(takes_jtag(&instances(fabric)?))
}

fn takes_jtag(instances: &[Instance<'_>]) -> bool {
    instances.iter().any(|instance| {
        instance
            .inputs
            .iter()
            .chain(&instance.outputs)
            .chain(&instance.inouts)
            .any(|(_, pin)| (26..=28).contains(pin))
    })
}

/// A processor peripheral that `board::init()` sets up, for firmware that has
/// no generated `board.rs`.
#[derive(Debug, PartialEq, Eq)]
pub struct Start {
    /// The library core, such as `uart1`.
    pub core: String,
    /// The system clock is the first argument.
    pub clock: bool,
    pub arguments: Vec<u32>,
}

/// What [`board_source`] does for each core besides naming its registers.
pub fn starts(fabric: &Fabric, baud: u32) -> Result<Vec<Start>> {
    let mut out = Vec::new();
    for instance in instances(fabric)? {
        let start = |core: String, clock, arguments| {
            Some(Start {
                core,
                clock,
                arguments,
            })
        };
        let lanes = || {
            let library = LIBRARY.iter().find(|l| l.handle == instance.handle);
            let library = library.expect("a peripheral core is in the library");
            timer_lanes(library, &fabric.cores[instance.name].pins)
        };
        let has = |port| {
            let mut ports = instance.inputs.iter().chain(&instance.outputs);
            u32::from(ports.any(|(name, _)| *name == port))
        };
        out.extend(match instance.handle {
            Handle::Uart(n) => start(format!("uart{n}"), true, vec![baud, has("cts"), has("rts")]),
            Handle::Spi(_) if instance.module == "weird_qspi0" => {
                start("qspi0".into(), false, vec![])
            }
            Handle::Spi(n) => start(format!("spi{n}"), false, vec![]),
            Handle::I2c(n) => start(format!("i2c{n}"), true, vec![]),
            Handle::Timer(n) => start(format!("gptimer{n}"), true, vec![lanes()]),
            Handle::Port(n) => start(format!("gpio{n}"), false, vec![lanes()]),
            Handle::Can => start("can0".into(), true, vec![CAN_BITRATE]),
            Handle::Mac => start("mac0".into(), true, vec![]),
            _ => None,
        });
    }
    Ok(out)
}

/// What Arduino and MicroPython reach through the circuit, one entry per core:
/// its kind, number and used lanes, the address of its registers, and the pin
/// on each lane, 255 for none. `weird-hal-ffi` reads these words.
pub fn connections(fabric: &Fabric) -> Result<Vec<[u32; 6]>> {
    let mut out = Vec::new();
    for instance in instances(fabric)? {
        let (kind, number) = match instance.handle {
            Handle::Gpio => (0, instance.irq.unwrap_or_default() as u8),
            Handle::Port(n) => (1, n),
            Handle::Uart(n) => (2, n),
            Handle::FabricSpi => (3, 0),
            Handle::I2c(n) => (4, n),
            Handle::Pwm => (5, 0),
            Handle::Timer(n) => (6, n),
            Handle::Adc(n) => (7, n),
            Handle::Can => (8, 0),
            _ => continue,
        };
        let library = LIBRARY.iter().find(|l| l.handle == instance.handle);
        let library = library.expect("the core is in the library");
        let pins = &fabric.cores[instance.name].pins;
        let mut pads = [255; 16];
        for (pad, port) in pads.iter_mut().zip(
            library
                .outputs
                .iter()
                .chain(library.inputs)
                .chain(library.inouts),
        ) {
            if let Some(pin) = pins.get(*port) {
                *pad = package_pin(pin)? as u8;
            }
        }
        let base = instance
            .slot
            .map_or(0, |slot| BUS_BASE + slot as u32 * CORE_SPAN);
        let lanes = timer_lanes(library, pins) << 16;
        let mut words = [kind | u32::from(number) << 8 | lanes, base, 0, 0, 0, 0];
        for (word, pads) in words[2..].iter_mut().zip(pads.chunks_exact(4)) {
            *word = u32::from_le_bytes(pads.try_into()?);
        }
        out.push(words);
    }
    Ok(out)
}

/// The field of `Fabric` with the USB port, if the circuit has it.
pub fn usb_core(fabric: &Fabric) -> Option<&str> {
    let mut cores = fabric.cores.iter();
    cores.find_map(|(name, core)| (core.core.as_deref() == Some("usb0")).then_some(name.as_str()))
}

/// `board.rs` items for a fabric: the handles and the `init()` that loads it.
pub fn board_source(fabric: &Fabric, image: u32, baud: u32) -> Result<String> {
    board_source_for_boot(fabric, Some(image), baud, false)
}

pub(crate) fn board_source_for_boot(
    fabric: &Fabric,
    image: Option<u32>,
    baud: u32,
    usb_app: bool,
) -> Result<String> {
    let (start, separate) = match image {
        Some(address) => (format!("start({address:#x} as *const u32"), ""),
        // Unpacking takes 4 KiB of stack, which the caller gets back.
        None => (
            "start_from_words(weird_flash_protocol::fabric::unpack(include_bytes!(env!(\"WEIRDO_PACKED_FABRIC\")))".to_owned(),
            "#[inline(never)]\n",
        ),
    };
    let instances = instances(fabric)?;
    let mut fields = String::new();
    let mut values = String::new();
    for instance in instances.iter().filter(|i| i.handle != Handle::Capture) {
        let base = instance.slot.map(|slot| BUS_BASE + slot as u32 * CORE_SPAN);
        let address = || base.context("fabric register handle has no bus slot");
        let (kind, value) = match instance.handle {
            Handle::Capture => unreachable!("filtered out"),
            Handle::Core | Handle::ExtInt => (
                "weird_hal::chip::fabric::Core".to_owned(),
                "weird_hal::chip::fabric::Core::new()".to_owned(),
            ),
            Handle::Uart(n) => {
                let has = |port| {
                    instance
                        .inputs
                        .iter()
                        .chain(&instance.outputs)
                        .any(|(name, _)| *name == port)
                };
                let mut value = format!("weird_hal::chip::uart::Uart{n}::new(clock_hz, {baud})");
                if has("cts") || has("rts") {
                    value += &format!(".with_flow_control({}, {})", has("cts"), has("rts"));
                }
                (format!("weird_hal::chip::uart::Uart{n}"), value)
            }
            Handle::Spi(n) => (
                format!("weird_hal::chip::spi::Spi{n}"),
                if instance.module == "weird_qspi0" {
                    "weird_hal::chip::spi::Spi0::new_quad()".to_owned()
                } else {
                    format!("weird_hal::chip::spi::Spi{n}::new()")
                },
            ),
            Handle::FabricSpi => (
                "weird_hal::chip::fabric::Spi".to_owned(),
                format!(
                    "weird_hal::chip::fabric::Spi::at({:#x}, CORE_CLOCK_HZ)",
                    address()?
                ),
            ),
            Handle::I2c(n) => (
                format!("weird_hal::chip::i2c::I2c{n}"),
                format!("weird_hal::chip::i2c::I2c{n}::new(clock_hz)"),
            ),
            Handle::Timer(n) => {
                let library = LIBRARY
                    .iter()
                    .find(|l| l.handle == Handle::Timer(n))
                    .expect("timer core is in the library");
                let pins = &fabric.cores[instance.name].pins;
                (
                    format!("weird_hal::chip::timer::Timer{n}"),
                    format!(
                        "weird_hal::chip::timer::Timer{n}::new(clock_hz, {:#04x})",
                        timer_lanes(library, pins)
                    ),
                )
            }
            Handle::Port(n) => {
                let library = LIBRARY
                    .iter()
                    .find(|l| l.handle == Handle::Port(n))
                    .expect("port core is in the library");
                let pins = &fabric.cores[instance.name].pins;
                (
                    format!("weird_hal::chip::port::Port{n}"),
                    format!(
                        "weird_hal::chip::port::Port{n}::new({:#06x})",
                        timer_lanes(library, pins)
                    ),
                )
            }
            Handle::Can => (
                "weird_hal::chip::can::Can".to_owned(),
                "weird_hal::chip::can::Can::new(clock_hz, 125_000)".to_owned(),
            ),
            Handle::Usb => (
                "weird_hal::chip::usb::UsbSerial".to_owned(),
                format!(
                    "weird_hal::chip::usb::UsbSerial::new(){}{}",
                    if usb_app { ".with_loader_reset()" } else { "" },
                    if fabric.capture.is_some() {
                        ".with_capture()"
                    } else {
                        ""
                    }
                ),
            ),
            Handle::Pwm => (
                "weird_hal::chip::fabric::Pwm".to_owned(),
                format!(
                    "weird_hal::chip::fabric::Pwm::at({:#x}, CORE_CLOCK_HZ)",
                    address()?
                ),
            ),
            Handle::Scope => (
                "weird_hal::chip::fabric::Scope".to_owned(),
                format!("weird_hal::chip::fabric::Scope::at({:#x})", address()?),
            ),
            Handle::Gpio => (
                "weird_hal::chip::fabric::Gpio".to_owned(),
                format!("weird_hal::chip::fabric::Gpio::at({:#x})", address()?),
            ),
            Handle::Dac => (
                "weird_hal::chip::fabric::Dac".to_owned(),
                format!("weird_hal::chip::fabric::Dac::at({:#x})", address()?),
            ),
            Handle::Adc(n) => (
                "weird_hal::chip::fabric::Adc".to_owned(),
                format!(
                    "weird_hal::chip::fabric::Adc::at({:#x}, CORE_CLOCK_HZ, {n})",
                    address()?
                ),
            ),
            Handle::Mac => (
                "weird_hal::chip::mac::Mac".to_owned(),
                "weird_hal::chip::mac::Mac::new(clock_hz)".to_owned(),
            ),
            Handle::Comparators => (
                "(weird_hal::chip::fabric::Comparator, weird_hal::chip::fabric::Comparator)"
                    .to_owned(),
                format!(
                    "weird_hal::chip::fabric::Comparator::pair({:#x})",
                    address()?
                ),
            ),
            Handle::Comparator => (
                "weird_hal::chip::fabric::Comparator".to_owned(),
                format!("weird_hal::chip::fabric::Comparator::at({:#x})", address()?),
            ),
            Handle::Registers(count) => (
                format!("weird_hal::chip::fabric::Registers<{count}>"),
                format!("weird_hal::chip::fabric::Registers::at({:#x})", address()?),
            ),
        };
        if let Some(base) = base {
            writeln!(
                fields,
                "    /// Registers at `{base:#x}`.\n    pub {}: {kind},",
                instance.name
            )?;
        } else {
            writeln!(fields, "    pub {}: {kind},", instance.name)?;
        }
        writeln!(values, "            {}: {value},", instance.name)?;
        if let Some(line) = instance.irq {
            writeln!(
                fields,
                "    /// Interrupt line {line} of the fabric, raised by `{0}`.\n    pub {0}_irq: weird_hal::chip::fabric::Interrupt,",
                instance.name
            )?;
            writeln!(
                values,
                "            {}_irq: weird_hal::chip::fabric::Interrupt::new({line}),",
                instance.name
            )?;
        }
    }
    let jtag = takes_jtag(&instances);
    let clock = clock_hz(fabric);
    let core_clock = core_hz(fabric);
    Ok(format!(
        "/// One handle per core in `[fabric.cores]`.\npub struct Fabric {{\n{fields}}}\n/// The chip and the cores loaded into its fabric.\npub struct Board {{\n    pub chip: weird_hal::chip::Peripherals,\n    pub fabric: Fabric,\n}}\n/// Fabric and bus clock in hertz, if the fabric PLL locks.\npub const FABRIC_CLOCK_HZ: u32 = {clock};\n/// Configured core clock in hertz; maximum input rate for an external clock.\npub const CORE_CLOCK_HZ: u32 = {core_clock};\n/// Load the fabric and take its cores. Call once.\n{separate}pub fn init() -> Board {{\n    let chip = weird_hal::chip::init();\n    // SAFETY: a complete image for this part is at this address before the\n    // program starts, and the handles below match the cores built into it.\n    let fabric = unsafe {{\n        let clock_hz = weird_hal::chip::fabric::{start}, {jtag}, FABRIC_CLOCK_HZ);\n        let _ = clock_hz;\n        Fabric {{\n{values}        }}\n    }};\n    Board {{ chip, fabric }}\n}}\n"
    ))
}
