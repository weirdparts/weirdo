//! The build request weirdo hands `ag32-fabric build`: the design and every
//! setting the build takes, as typed fields.
//!
//! Format 1:
//! ```json
//! {"format": 1, "directory": "...", "sources": ["top.v"], "top": "top",
//!  "constraints": "board.pcf", "device": "AGRV2KQ32", "hse_mhz": 8,
//!  "sysclk_mhz": 48, "timing_mhz": null, "core_instances": [],
//!  "pull_ups": ["PIN_8"], "usb_divider": null, "oscillator_calibration": null,
//!  "dense": false, "native_clock_enable": true, "hard_carry": true,
//!  "mcu_cone_depth": null, "seed_waves": [[1, 2, 3, 4]], "attempt_timeout": 120,
//!  "timing_allow_fail": false, "multicycle": {"core_dim": 2},
//!  "false_paths": ["core_sync"], "input_delay_ns": {"edges_pulse": 4.0},
//!  "output_delay_ns": {"dim_out": 2.5}, "slow_slew": ["PIN_7"],
//!  "open_drain": [], "low_drive": [], "bus_hold": ["PIN_26"]}
//! `multicycle` and `false_paths` name registers by the prefix of their output
//! signals (a core instance); the pin delays name top-level ports.
//! ```
//! Files are named relative to `directory`. Unknown fields are refused.
//! Optional `pin_clock_hz` selects Q32 PIN21 at 1..=6000000 Hz.
//! `pin_clock_buffer` selects 0..=4 (default 0).
//! An independent IO5 clock can select a distinct `pin_clock2_buffer`.
//! `pin_clock2_hz` sets the independent PIN5 burst
//! rate of 1..=7500000 Hz. Both limits are independent of the processor's
//! `sysclk_mhz` and cannot be combined with `timing_mhz`.
//! With `pin_clock_enable: 5`, `pin_clock_enable_mode` may select
//! `combinational`. Existing gates default to `registered`.

use super::Project;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The request format this engine reads.
pub const FORMAT: u64 = 1;

const FIELDS: &[&str] = &[
    "format",
    "directory",
    "sources",
    "top",
    "constraints",
    "device",
    "hse_mhz",
    "sysclk_mhz",
    "timing_mhz",
    "pin_clock_hz",
    "pin_clock_buffer",
    "pin_clock2_buffer",
    "pin_clock_enable",
    "pin_clock_enable_mode",
    "pin_clock2_hz",
    "core_instances",
    "pull_ups",
    "usb_divider",
    "oscillator_calibration",
    "dense",
    "native_clock_enable",
    "hard_carry",
    "mcu_cone_depth",
    "seed_waves",
    "attempt_timeout",
    "timing_allow_fail",
    "multicycle",
    "false_paths",
    "paths",
    "input_delay_ns",
    "output_delay_ns",
    "slow_slew",
    "open_drain",
    "low_drive",
    "bus_hold",
];

/// A parsed build request.
#[derive(Clone, Debug)]
pub struct FabricRequest {
    /// Where the design's files are and the image is written.
    pub directory: PathBuf,
    /// Verilog sources, relative to `directory`.
    pub sources: Vec<String>,
    /// Top module.
    pub top: Option<String>,
    /// Pin constraints (PCF), relative to `directory`.
    pub constraints: Option<String>,
    /// AGRV2K package. L64 and L100 support internal fabric and scalar inputs, outputs and bidirectional I/O on all mapped pads.
    pub device: String,
    /// External oscillator, MHz.
    pub hse_mhz: Option<u32>,
    /// System (bus) clock, MHz.
    pub sysclk_mhz: Option<u32>,
    /// Placement seeds in the order tried; the widest wave sets how many run
    /// at once, and a failed seed makes room for the next.
    pub seed_waves: Vec<Vec<u32>>,
    /// Seconds per place-and-route attempt.
    pub attempt_timeout: Option<f64>,
    /// Map clock enables onto the slices' native enables.
    pub native_clock_enable: bool,
    /// Map adders onto the hard carry chain.
    pub hard_carry: bool,
    /// Engine options the typed fields set.
    pub options: BTreeMap<String, String>,
}

fn strings(v: &Value, what: &str) -> Result<Vec<String>> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => items
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_string)
                    .with_context(|| format!("{what} must be strings"))
            })
            .collect(),
        _ => bail!("{what} must be a list"),
    }
}

fn number(m: &Map<String, Value>, key: &str) -> Result<Option<u32>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .with_context(|| format!("{key} must be a non-negative integer"))?;
            Ok(Some(n))
        }
    }
}

/// `{"name": number, ...}` as `name=number,...`.
fn numbers(m: &Map<String, Value>, key: &str) -> Result<Option<String>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(items)) => {
            let mut out = Vec::new();
            for (name, v) in items {
                let n = v
                    .as_f64()
                    .filter(|n| *n >= 0.0)
                    .with_context(|| format!("{key}.{name} must be a non-negative number"))?;
                ensure!(
                    !name.is_empty() && !name.contains([',', '=']),
                    "{key} has an unusable name '{name}'"
                );
                out.push(format!("{name}={n}"));
            }
            Ok((!out.is_empty()).then(|| out.join(",")))
        }
        Some(_) => bail!("{key} must be an object of numbers"),
    }
}

fn flag(m: &Map<String, Value>, key: &str, default: bool) -> Result<bool> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_bool()
            .with_context(|| format!("{key} must be true or false")),
    }
}

impl FabricRequest {
    /// Parse a request.
    pub fn parse(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text).context("the request is not JSON")?;
        let m = v.as_object().context("the request is not a JSON object")?;
        let format = m
            .get("format")
            .and_then(Value::as_u64)
            .context("the request has no format")?;
        ensure!(
            format == FORMAT,
            "request format {format} is not supported by ag32-fabric {} (format {FORMAT})",
            crate::VERSION
        );
        if let Some(unknown) = m.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            bail!("unknown request field '{unknown}'");
        }
        let seed_waves = m
            .get("seed_waves")
            .and_then(Value::as_array)
            .context("seed_waves must be a list of lists")?
            .iter()
            .map(|wave| {
                wave.as_array()
                    .context("seed_waves must be a list of lists")?
                    .iter()
                    .map(|s| {
                        s.as_u64()
                            .and_then(|s| u32::try_from(s).ok())
                            .context(super::project::SEED_RANGE)
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            !seed_waves.is_empty() && seed_waves.iter().all(|w| !w.is_empty()),
            "no placement seeds"
        );
        let device = m
            .get("device")
            .and_then(Value::as_str)
            .context("device")?
            .to_string();
        let pad_free = crate::emit::device::uses_large_package_pads(&device);
        ensure!(
            pad_free || device == "AGRV2KL48" || device == "AGRV2KQ32",
            "unknown device {device}"
        );
        let text_field = |key: &str| -> Result<Option<String>> {
            match m.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => Ok(Some(
                    v.as_str()
                        .with_context(|| format!("{key} must be a string"))?
                        .to_string(),
                )),
            }
        };

        let mut options = BTreeMap::new();
        if let Some(hz) = number(m, "pin_clock_hz")? {
            ensure!(
                device == "AGRV2KQ32" && (1..=crate::clockbram::pin_entry::MAX_HZ).contains(&hz),
                "pin_clock_hz requires Q32 and a rate in 1..={}",
                crate::clockbram::pin_entry::MAX_HZ
            );
            ensure!(
                number(m, "timing_mhz")?.is_none(),
                "pin_clock_hz cannot be combined with timing_mhz"
            );
            options.insert("AGRV2K_PIN_CLOCK0".into(), "1".into());
            options.insert("AGRV2K_PIN_CLOCK_HZ".into(), hz.to_string());
            options.insert("AGRV2K_CLK_SEAM".into(), "0".into());
        }

        if let Some(pin) = number(m, "pin_clock_enable")? {
            ensure!(
                pin == 5 && options.contains_key("AGRV2K_PIN_CLOCK0"),
                "pin_clock_enable requires PIN5 and pin_clock_hz"
            );
            options.insert("AGRV2K_PIN_ENABLE5".into(), "1".into());
        }

        if let Some(value) = m.get("pin_clock_enable_mode") {
            use crate::clockbram::enable_entry::{MODE_OPTION, parse_mode};
            ensure!(
                options.contains_key("AGRV2K_PIN_ENABLE5"),
                "pin_clock_enable_mode requires pin_clock_enable"
            );
            let mode = value
                .as_str()
                .context("pin_clock_enable_mode must be a string")?;
            parse_mode(mode)?;
            options.insert(MODE_OPTION.into(), mode.into());
        }

        if let Some(hz) = number(m, "pin_clock2_hz")? {
            use crate::clockbram::enable_entry::{CLOCK_OPTION, RATE_OPTION, SECOND_MAX_HZ};
            ensure!(
                options.contains_key("AGRV2K_PIN_CLOCK0")
                    && !options.contains_key("AGRV2K_PIN_ENABLE5")
                    && (1..=SECOND_MAX_HZ).contains(&hz),
                "pin_clock2_hz requires pin_clock_hz, no gate and a rate in 1..={SECOND_MAX_HZ}"
            );
            // Require the actual buffer to survive synthesis. split::lower
            // checks the request against the cells before merging the spines.
            options.insert(CLOCK_OPTION.into(), "1".into());
            options.insert(RATE_OPTION.into(), hz.to_string());
        }

        if let Some(buffer) = number(m, "pin_clock_buffer")? {
            use crate::clockbram::pin_entry::BUFFER_OPTION;
            ensure!(
                options.contains_key("AGRV2K_PIN_CLOCK0") && buffer <= 4,
                "pin_clock_buffer requires PIN21 buffer 0..=4"
            );
            if buffer != 0 {
                options.insert(BUFFER_OPTION.into(), buffer.to_string());
            }
        }
        if let Some(second) = number(m, "pin_clock2_buffer")? {
            use crate::clockbram::enable_entry::{CLOCK_OPTION, SECOND_BUFFER_OPTION};
            ensure!(
                options.contains_key("AGRV2K_PIN_CLOCK0")
                    && !options.contains_key("AGRV2K_PIN_ENABLE5")
                    && second <= 4
                    && second != number(m, "pin_clock_buffer")?.unwrap_or(0),
                "pin_clock2_buffer requires PIN21, no gate and a distinct buffer in 0..=4"
            );
            options.insert(CLOCK_OPTION.into(), "1".into());
            options.insert(SECOND_BUFFER_OPTION.into(), second.to_string());
        }
        let pull_ups = strings(m.get("pull_ups").unwrap_or(&Value::Null), "pull_ups")?;
        options.insert("AGRV2K_Q32_PULLUP".to_string(), pull_ups.join(","));
        for (key, option) in [
            ("slow_slew", "AGRV2K_Q32_SLOW_SLEW"),
            ("open_drain", "AGRV2K_Q32_OPEN_DRAIN"),
            ("low_drive", "AGRV2K_Q32_LOW_DRIVE"),
            ("bus_hold", "AGRV2K_Q32_BUS_HOLD"),
        ] {
            let pins = strings(m.get(key).unwrap_or(&Value::Null), key)?;
            if !pins.is_empty() {
                options.insert(option.to_string(), pins.join(","));
            }
        }
        if flag(m, "dense", false)? {
            for key in ["AGRV2K_ABC9", "AGRV2K_ABC9_AREA", "AGRV2K_CARRY_SEGMENTS"] {
                options.insert(key.to_string(), "1".to_string());
            }
        }
        if let Some(n) = number(m, "usb_divider")? {
            options.insert("AGRV2K_Q32_USB_DIVIDER".to_string(), n.to_string());
        }
        if let Some(n) = number(m, "oscillator_calibration")? {
            options.insert("AGRV2K_Q32_PLL_OSC".to_string(), n.to_string());
        }
        if flag(m, "timing_allow_fail", false)? {
            options.insert("AGRV2K_TIMING_ALLOW_FAIL".to_string(), "1".to_string());
        }
        for (key, option) in [
            ("multicycle", "AGRV2K_TIMING_MULTICYCLE"),
            ("input_delay_ns", "AGRV2K_INPUT_DELAY_NS"),
            ("output_delay_ns", "AGRV2K_OUTPUT_DELAY_NS"),
        ] {
            if let Some(spec) = numbers(m, key)? {
                options.insert(option.to_string(), spec);
            }
        }
        if let Some(paths) = m.get("paths") {
            let spec = serde_json::to_string(paths)?;
            let parsed = crate::timing_paths::parse(&spec)?;
            if !parsed.is_empty() {
                options.insert("AGRV2K_TIMING_PATHS".to_string(), spec);
            }
        }
        let false_paths = strings(m.get("false_paths").unwrap_or(&Value::Null), "false_paths")?;
        if !false_paths.is_empty() {
            options.insert("AGRV2K_TIMING_FALSE".to_string(), false_paths.join(","));
        }
        if let Some(n) = number(m, "mcu_cone_depth")? {
            options.insert("AGRV2K_MCU_CONE_DEPTH".to_string(), n.to_string());
        }
        let core_instances = strings(
            m.get("core_instances").unwrap_or(&Value::Null),
            "core_instances",
        )?;
        if let Some(n) = number(m, "timing_mhz")? {
            options.insert("AGRV2K_TIMING_MHZ".to_string(), n.to_string());
            options.insert(
                "AGRV2K_CORE_INSTANCES".to_string(),
                core_instances.join(","),
            );
        }

        if pad_free {
            ensure!(
                !options
                    .iter()
                    .any(|(k, v)| k.starts_with("AGRV2K_Q32_") && !v.is_empty())
                    && !options.contains_key("AGRV2K_INPUT_DELAY_NS")
                    && !options.contains_key("AGRV2K_OUTPUT_DELAY_NS"),
                "{device} supports internal fabric and scalar I/O. Omit pin delays and package-specific pad or clock settings"
            );
        }
        Ok(FabricRequest {
            directory: m
                .get("directory")
                .and_then(Value::as_str)
                .context("directory")?
                .into(),
            sources: strings(m.get("sources").unwrap_or(&Value::Null), "sources")?,
            top: text_field("top")?,
            constraints: text_field("constraints")?,
            device,
            hse_mhz: number(m, "hse_mhz")?,
            sysclk_mhz: number(m, "sysclk_mhz")?,
            seed_waves,
            attempt_timeout: match m.get("attempt_timeout") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_f64().context("attempt_timeout must be a number")?),
            },
            native_clock_enable: flag(m, "native_clock_enable", true)?,
            hard_carry: flag(m, "hard_carry", true)?,
            options,
        })
    }

    /// The design files, relative to `directory`.
    pub fn files(&self) -> Vec<&str> {
        self.sources
            .iter()
            .map(String::as_str)
            .chain(self.constraints.as_deref())
            .collect()
    }

    /// The project for a copy of the design's files in `root`.
    pub fn project(&self, root: &Path) -> Project {
        let mut project = Project::new(root, &self.device);
        project.sources = self.sources.iter().map(|s| root.join(s)).collect();
        project.top = self.top.clone();
        project.pcf = self.constraints.as_ref().map(|c| root.join(c));
        project.hse = self.hse_mhz.map(|n| n.to_string());
        project.sysclk = self.sysclk_mhz.map(|n| n.to_string());
        project
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"{"format": 1, "directory": "/d", "device": "AGRV2KQ32",
        "sources": ["top.v"], "seed_waves": [[1]]}"#;

    #[test]
    fn recovered_packages_accept_internal_logic_and_refuse_pad_settings() {
        for package in ["AGRV2KL64", "AGRV2KL100"] {
            let mut request: Value = serde_json::from_str(MINIMAL).unwrap();
            request["device"] = Value::from(package);
            assert!(FabricRequest::parse(&request.to_string()).is_ok());
            for (key, value) in [
                ("pull_ups", serde_json::json!(["PIN_8"])),
                ("input_delay_ns", serde_json::json!({"PIN_8": 2})),
                ("oscillator_calibration", serde_json::json!(20)),
            ] {
                let mut invalid = request.clone();
                invalid[key] = value;
                assert!(
                    FabricRequest::parse(&invalid.to_string())
                        .unwrap_err()
                        .to_string()
                        .contains("internal fabric and scalar I/O")
                );
            }
        }
    }

    #[test]
    fn bounded_pin_clock_request_is_checked() {
        let with = |value: &str| MINIMAL.replacen('{', &format!("{{\"pin_clock_hz\":{value},"), 1);
        let request = FabricRequest::parse(&with("500000")).unwrap();
        assert_eq!(request.options["AGRV2K_PIN_CLOCK0"], "1");
        assert_eq!(request.options["AGRV2K_PIN_CLOCK_HZ"], "500000");
        assert_eq!(request.options["AGRV2K_CLK_SEAM"], "0");
        let buffered =
            |s: &str, n: &str| s.replacen('{', &format!("{{\"pin_clock_buffer\":{n},"), 1);
        for n in 1..=4 {
            let req = FabricRequest::parse(&buffered(&with("500000"), &n.to_string())).unwrap();
            assert_eq!(req.options["AGRV2K_PIN_BUFFER"], n.to_string());
        }
        for n in ["5", "-1", "true", "1.5", "\"1\""] {
            assert!(FabricRequest::parse(&buffered(&with("500000"), n)).is_err());
        }
        assert!(FabricRequest::parse(&buffered(MINIMAL, "1")).is_err());
        let gated = with("500000").replacen('{', "{\"pin_clock_enable\":5,", 1);
        assert_eq!(
            FabricRequest::parse(&gated).unwrap().options["AGRV2K_PIN_ENABLE5"],
            "1"
        );
        for bad in [
            gated.replace("enable\":5", "enable\":14"),
            MINIMAL.replacen('{', "{\"pin_clock_enable\":5,", 1),
        ] {
            assert!(FabricRequest::parse(&bad).is_err());
        }

        let with_mode = |s: &str, mode: &str| {
            s.replacen('{', &format!("{{\"pin_clock_enable_mode\":{mode},"), 1)
        };
        for mode in ["registered", "combinational"] {
            let req = FabricRequest::parse(&with_mode(&gated, &format!("\"{mode}\""))).unwrap();
            assert_eq!(req.options["AGRV2K_PIN_ENABLE_MODE"], mode);
        }
        for bad in ["null", "0", "false", "\"rising\"", "\"\""] {
            assert!(FabricRequest::parse(&with_mode(&gated, bad)).is_err());
        }
        assert!(FabricRequest::parse(&with_mode(&with("1"), "\"registered\"")).is_err());
        let second =
            |s: &str, rate: &str| s.replacen('{', &format!("{{\"pin_clock2_hz\":{rate},"), 1);
        for n in 1..=4 {
            for mode in ["registered", "combinational"] {
                let selected = buffered(&with_mode(&gated, &format!("\"{mode}\"")), &n.to_string());
                let req = FabricRequest::parse(&selected).unwrap();
                assert_eq!(req.options["AGRV2K_PIN_BUFFER"], n.to_string());
                assert_eq!(req.options["AGRV2K_PIN_ENABLE_MODE"], mode);
            }
        }
        for a in 0..5 {
            for b in 0..=5 {
                let pair = buffered(&second(&with("500000"), "7500000"), &a.to_string()).replacen(
                    '{',
                    &format!("{{\"pin_clock2_buffer\":{b},"),
                    1,
                );
                assert_eq!(FabricRequest::parse(&pair).is_ok(), a != b && b < 5);
            }
        }
        let dual = FabricRequest::parse(&second(&with("500000"), "7500000")).unwrap();
        assert_eq!(dual.options["AGRV2K_PIN_CLOCK1_HZ"], "7500000");
        assert_eq!(dual.options["AGRV2K_PIN_CLOCK1"], "1");
        assert_eq!(dual.options["AGRV2K_PIN_CLOCK_HZ"], "500000");
        assert!(FabricRequest::parse(&second(MINIMAL, "1")).is_err());
        assert!(FabricRequest::parse(&second(&gated, "1")).is_err());
        for rate in ["0", "7500001", "true", "1.5", "\"500000\""] {
            assert!(FabricRequest::parse(&second(&with("500000"), rate)).is_err());
        }
        let max = FabricRequest::parse(&with("6000000")).unwrap();
        assert_eq!(max.options["AGRV2K_PIN_CLOCK_HZ"], "6000000");
        for value in ["0", "6000001", "0.5", "true", "\"500000\""] {
            assert!(FabricRequest::parse(&with(value)).is_err());
        }
        assert!(FabricRequest::parse(&with("500000").replace("AGRV2KQ32", "AGRV2KL48")).is_err());
        assert!(
            FabricRequest::parse(&with("500000").replacen('{', "{\"timing_mhz\":10,", 1)).is_err()
        );
    }

    #[test]
    fn typed_fields_set_engine_options() {
        let r = FabricRequest::parse(
            r#"{"format": 1, "directory": "/d", "device": "AGRV2KQ32", "sources": ["top.v"],
            "constraints": "board.pcf", "seed_waves": [[1, 2]], "dense": true,
            "pull_ups": ["PIN_8", "PIN_2"], "usb_divider": 5, "timing_mhz": 40,
            "core_instances": ["a", "b"], "hard_carry": false}"#,
        )
        .unwrap();
        assert_eq!(r.options["AGRV2K_Q32_PULLUP"], "PIN_8,PIN_2");
        assert_eq!(r.options["AGRV2K_ABC9_AREA"], "1");
        assert_eq!(r.options["AGRV2K_Q32_USB_DIVIDER"], "5");
        assert_eq!(r.options["AGRV2K_CORE_INSTANCES"], "a,b");
        assert!(!r.hard_carry && r.native_clock_enable);
        assert_eq!(r.files(), ["top.v", "board.pcf"]);
        let p = r.project(Path::new("/w"));
        assert_eq!(p.pcf.as_deref(), Some(Path::new("/w/board.pcf")));
        assert_eq!(p.device, "AGRV2KQ32");
    }

    #[test]
    fn refuses_unknown_fields_formats_and_seeds() {
        assert!(FabricRequest::parse(MINIMAL).is_ok());
        let with = |extra: &str| MINIMAL.replacen('{', &format!("{{{extra},"), 1);
        let err = |text: String| FabricRequest::parse(&text).unwrap_err().to_string();
        assert_eq!(err(with(r#""env": {}"#)), "unknown request field 'env'");
        assert!(err(MINIMAL.replace(r#""format": 1"#, r#""format": 2"#)).contains("format 2"));
        assert!(err(MINIMAL.replace("[[1]]", "[[4294967296]]")).contains("4294967295"));
        assert_eq!(err(MINIMAL.replace("[[1]]", "[[]]")), "no placement seeds");
        assert_eq!(err(MINIMAL.replace("AGRV2KQ32", "X")), "unknown device X");
    }
    #[test]
    fn source_specific_paths_are_validated_before_building() {
        let with = |paths: &str| MINIMAL.replacen('{', &format!("{{\"paths\":{paths},"), 1);
        let r = FabricRequest::parse(&with(r#"[{"from":"core_a","to":"core_b","multicycle":2}]"#))
            .unwrap();
        assert!(r.options["AGRV2K_TIMING_PATHS"].contains("core_a"));
        for bad in [
            r#"{}"#,
            r#"[{"from":"a","to":"b"}]"#,
            r#"[{"from":"a","to":"b","multicycle":0}]"#,
            r#"[{"from":"a","to":"b","multicycle":2,"false_path":true}]"#,
            r#"[{"from":"a","to":"b","false_path":true,"typo":1}]"#,
        ] {
            assert!(FabricRequest::parse(&with(bad)).is_err(), "{bad}");
        }
    }
}
