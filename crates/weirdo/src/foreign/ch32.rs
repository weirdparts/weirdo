//! Experimental CH32X035 Arduino builds for the G8U6 and C8T6 parts. arduino-cli compiles the shared core,
//! libraries and sketch into one archive; Cargo then links all of it into
//! the CH32 runtime binary, built with only the C ABI groups the sketch calls.
//! QingKe startup, the generated memory layout, board identity and the CH32
//! image checks are the same as for Rust projects.
use super::*;
use object::{Object, ObjectSymbol};
use std::collections::BTreeSet;
use weird_board_config::ch32::{self, Package};
mod features;
use features::FFI_FEATURES;

/// Runtime features offered by `chip` whose symbols appear in `symbols`.
pub(super) fn features_for<'a>(
    chip: &str,
    symbols: impl IntoIterator<Item = &'a str>,
) -> BTreeSet<&'static str> {
    let package = Package::of(chip);
    let mut features = BTreeSet::new();
    for symbol in symbols {
        for (prefix, feature, parts) in FFI_FEATURES {
            if symbol.starts_with(prefix) && package.is_some_and(|p| parts.contains(&p)) {
                features.insert(*feature);
            }
        }
    }
    features
}

/// C ABI functions the sketch can reach. A garbage-collected trial link of
/// the sketch archive keeps what `weird_foreign_main` and the constructor
/// arrays reach (the runtime references nothing else in it); lld lists only
/// the undefined symbols that live sections still reference.
pub(super) fn sketch_calls(llvm: &Path, sketch: &Path, work: &Path) -> Result<BTreeSet<String>> {
    let trial = work.join("sketch-live.elf");
    run(Command::new(llvm.join("rust-lld"))
        .args([
            "-flavor",
            "gnu",
            "--gc-sections",
            "--entry=weird_foreign_main",
            "--unresolved-symbols=ignore-all",
            "-o",
        ])
        .arg(&trial)
        .arg("--whole-archive")
        .arg(sketch)
        .arg("--no-whole-archive"))?;
    let bytes = fs::read(&trial)?;
    let file = object::File::parse(&*bytes)?;
    Ok(file
        .symbols()
        .filter(|s| s.is_undefined())
        .filter_map(|s| s.name().ok())
        .filter(|name| name.starts_with("weird_"))
        .map(str::to_owned)
        .collect())
}

/// Groups that were left out but whose functions the final image contains.
/// The linker keeps an unselected group's stub only when something calls it,
/// so any such group must be enabled rather than shipped as a stub.
pub(super) fn stubbed(
    elf: &Path,
    chip: &str,
    selected: &BTreeSet<&str>,
) -> Result<BTreeSet<&'static str>> {
    let bytes = fs::read(elf)?;
    let file = object::File::parse(&*bytes)?;
    let defined = file
        .symbols()
        .filter(|s| s.is_definition())
        .filter_map(|s| s.name().ok());
    Ok(features_for(chip, defined)
        .into_iter()
        .filter(|f| !selected.contains(f))
        .collect())
}

pub(super) fn validate(project: &Project) -> Result<()> {
    let c = &project.config;
    ensure!(
        c.framework == Framework::Arduino,
        ch32::MICROPYTHON_UNAVAILABLE
    );
    ensure!(
        c.features.is_empty(),
        "CH32X035 Arduino has no display or touch support"
    );
    ensure!(
        project.resolved.board.console.peripheral == "usb-cdc",
        "CH32X035 Arduino uses the USB CDC console; configure [usb] and console.peripheral = \"usb-cdc\""
    );
    Ok(())
}

pub(super) fn board_header(config: &Resolved) -> Result<String> {
    let board = &config.board;
    let chip = board.chip.as_str();
    let mut header = board_header_source(config)?;
    header.push_str("#define WEIRD_CH32 1\n#define WEIRD_PIN_COUNT 80\n");
    match ch32::Package::of(chip) {
        Some(ch32::Package::Lqfp48) => header.push_str(concat!(
            "#define WEIRD_CH32_LQFP48 1\n",
            "#define WEIRD_ADC_PIN(id) ((id) <= 7 || (id) == 32 || (id) == 33)\n",
            "#define WEIRD_CH32_I2C 1\n",
        )),
        _ => header.push_str(
            "#define WEIRD_ADC_PIN(id) ((id) <= 7 || (id) == 32 || (id) == 33 || (id) == 64 || (id) == 67)\n",
        ),
    }
    // A declared [spi.spi1] route, otherwise remap 0, is the default `SPI`.
    if ch32::Package::of(chip) == Some(ch32::Package::Lqfp48) {
        let (sck, mosi, miso) = board
            .spi
            .get("spi1")
            .map(|s| (s.sck.as_str(), s.mosi.as_str(), s.miso.as_str()))
            .unwrap_or(ch32::SPI_ROUTE);
        header.push_str(&format!(
            "#define WEIRD_SPI_SCK {}\n#define WEIRD_SPI_MOSI {}\n#define WEIRD_SPI_MISO {}\n",
            ch32::pad(chip, sck)?,
            ch32::pad(chip, mosi)?,
            ch32::pad(chip, miso)?,
        ));
    }
    // A board's declared I2C bus becomes the default `Wire` route.
    if let Some(bus) = board.buses.get("i2c1") {
        header.push_str(&format!(
            "#define WEIRD_I2C_SCL {}\n#define WEIRD_I2C_SDA {}\n",
            ch32::pad(chip, &bus.scl)?,
            ch32::pad(chip, &bus.sda)?,
        ));
    }
    if let Some(pd) = &board.usb_pd {
        header.push_str(&format!("#define WEIRD_USB_PD_MAX_MV {}\n", pd.max_mv));
    }
    // `[pioc]` reserves the PIOC SRAM; its pins are withheld from GPIO.
    if let Some(pioc) = &board.pioc {
        header.push_str("#define WEIRD_PIOC 1\n");
        for (name, pin) in [("IO0", &pioc.io0), ("IO1", &pioc.io1)] {
            if let Some(pin) = pin {
                header.push_str(&format!(
                    "#define WEIRD_PIOC_{name} {}\n",
                    ch32::pad(chip, pin)?
                ));
            }
        }
    }
    if let Some(usb) = &board.usb {
        // Keyboard.h, Mouse.h, MIDIUSB.h and the weird:: HID helpers check these.
        let hid = ch32::hid_reports(&usb.hid)?;
        if hid != 0 {
            header.push_str("#define WEIRD_USB_HID 1\n");
        }
        for (bit, name) in ch32::HID_REPORTS.iter().enumerate() {
            if hid & (1 << bit) != 0 {
                header.push_str(&format!(
                    "#define WEIRD_USB_HID_{} 1\n",
                    name.to_ascii_uppercase()
                ));
            }
        }
        if usb.midi {
            header.push_str("#define WEIRD_USB_MIDI 1\n");
        }
    }
    for (role, p) in &board.pins {
        let role = role.to_ascii_uppercase();
        header.push_str(&format!(
            "#define WEIRD_PIN_{role} {}\n#define WEIRD_PIN_{role}_ACTIVE_HIGH {}\n",
            ch32::board_pad(board, &p.pin)?,
            u8::from(p.active_high)
        ));
    }
    if board.pins.contains_key("status_led") {
        header.push_str("#define LED_BUILTIN WEIRD_PIN_STATUS_LED\n");
    }
    Ok(header)
}

/// Runtime features the board itself requires: its `[usb]` HID reports and
/// MIDI function are in the descriptors, so the runtime must enumerate and
/// service them even when the sketch never calls their API. The USB-PD sink is
/// sketch-driven instead (FFI_FEATURES): until a sketch opens it the board's Rd
/// alone holds the source at 5 V, so no PD code is linked.
pub(super) fn board_features(config: &Resolved) -> Result<BTreeSet<&'static str>> {
    let mut features = BTreeSet::new();
    if let Some(usb) = &config.board.usb {
        if ch32::hid_reports(&usb.hid)? != 0 {
            features.insert("usb-hid");
        }
        if usb.midi {
            features.insert("usb-midi");
        }
    }
    Ok(features)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_follow_the_part() {
        let lqfp = features_for("ch32x035c8t6", ["weird_i2c_open", "weird_spi_transfer"]);
        assert_eq!(lqfp.into_iter().collect::<Vec<_>>(), ["i2c", "spi"]);
        assert!(features_for("ch32x035g8u6", ["weird_i2c_open", "weird_spi_open"]).is_empty());
        assert!(
            features_for("ch32x035c8t6", ["weird_soft_spi_open", "weird_gpio_open"]).is_empty()
        );
        let both = features_for("ch32x035g8u6", ["weird_interrupts_set", "weird_adc_read"]);
        assert_eq!(both.into_iter().collect::<Vec<_>>(), ["analog", "irq"]);
    }

    // Every C ABI export that changes with a runtime feature needs a row, so a
    // sketch calling it never silently receives its WEIRD_NOT_SUPPORTED stub.
    #[test]
    fn every_feature_gated_export_has_a_group() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manifest: toml::Table =
            toml::from_str(&fs::read_to_string(root.join("runtimes/ch32/Cargo.toml")).unwrap())
                .unwrap();
        let mut groups = std::collections::BTreeMap::new();
        for (name, enables) in manifest["features"].as_table().unwrap() {
            if name == "default" || ch32::is_chip(name) {
                continue;
            }
            assert!(
                FFI_FEATURES.iter().any(|(_, f, _)| f == name),
                "runtime feature {name} has no FFI_FEATURES row"
            );
            for ffi in enables.as_array().unwrap() {
                let ffi = ffi
                    .as_str()
                    .unwrap()
                    .strip_prefix("weird-hal-ffi/")
                    .unwrap();
                groups.insert(ffi.to_owned(), name.clone());
            }
        }
        let exports = root.join("crates/weird-hal-ffi/src");
        let mut files = vec![exports.join("exports.rs")];
        for entry in fs::read_dir(exports.join("exports")).unwrap() {
            files.push(entry.unwrap().path());
        }
        let mut checked = 0;
        for file in files {
            let source = fs::read_to_string(&file).unwrap();
            for item in source.split("extern \"C\" fn ").skip(1) {
                let name = &item[..item.find('(').unwrap()];
                let body = &item[..item.find("\n}\n").unwrap_or(item.len())];
                let gated: BTreeSet<&str> = body
                    .split("feature = \"")
                    .skip(1)
                    .filter_map(|rest| groups.get(&rest[..rest.find('"').unwrap()]))
                    .map(String::as_str)
                    .collect();
                if gated.is_empty() {
                    continue;
                }
                checked += 1;
                assert!(
                    FFI_FEATURES
                        .iter()
                        .any(|(prefix, f, _)| name.starts_with(prefix) && gated.contains(f)),
                    "{name} depends on {gated:?} but no FFI_FEATURES row selects it"
                );
            }
        }
        assert!(checked >= 20, "found only {checked} feature-gated exports");
    }

    fn pico() -> Resolved {
        toml::from_str(concat!(
            "boot='ch32-internal-flash'\nexecutor='none'\n[board]\nschema=1\nid='pico'\n",
            "chip='ch32x035c8t6'\nrecovery='swd'\n[board.console]\nperipheral='usb-cdc'\n",
            "baud=115200\n[board.usb]\nvid=0x1209\npid=1\nsupply_mv=3300\n",
            "[memory]\nstack_size=4096\nheap_size=0\n[flash.application]\noffset=0\nsize=61440\n",
        ))
        .unwrap()
    }
    #[test]
    fn builtin_led_uses_the_configured_status_led() {
        let mut r = pico();
        assert!(!board_header(&r).unwrap().contains("LED_BUILTIN"));
        r.board = weird_board_config::Board::parse(weird_board_config::CHIARE).unwrap();
        let header = board_header(&r).unwrap();
        assert!(header.contains("#define WEIRD_PIN_STATUS_LED 44\n"));
        assert!(header.contains("#define LED_BUILTIN WEIRD_PIN_STATUS_LED\n"));
    }

    #[test]
    fn usb_functions_select_runtime_features_and_sketch_defines() {
        let mut r = pico();
        r.validate().unwrap();
        assert!(board_features(&r).unwrap().is_empty());
        let header = board_header(&r).unwrap();
        assert!(!header.contains("WEIRD_USB_HID") && !header.contains("WEIRD_USB_MIDI"));
        let usb = r.board.usb.as_mut().unwrap();
        usb.hid = vec!["mouse".into(), "gamepad".into()];
        usb.midi = true;
        r.board.usb_pd = Some(weird_board_config::UsbPd { max_mv: 5000 });
        r.validate().unwrap();
        // PD stays sketch-driven: only a sketch calling weird_usbpd_* links it.
        assert_eq!(
            board_features(&r).unwrap().into_iter().collect::<Vec<_>>(),
            ["usb-hid", "usb-midi"]
        );
        let sketch = features_for("ch32x035g8u6", ["weird_usbpd_open", "weird_usb_hid_send"]);
        assert_eq!(
            sketch.into_iter().collect::<Vec<_>>(),
            ["pd-sink", "usb-hid"]
        );
        let header = board_header(&r).unwrap();
        for define in [
            "WEIRD_USB_HID 1",
            "WEIRD_USB_HID_MOUSE 1",
            "WEIRD_USB_HID_GAMEPAD 1",
            "WEIRD_USB_MIDI 1",
            "WEIRD_USB_PD_MAX_MV 5000",
        ] {
            assert!(header.contains(define), "{define}");
        }
        assert!(!header.contains("WEIRD_USB_HID_KEYBOARD"));
    }
}
