//! Development build with real Yosys; hardware loading is a separate step.
use std::{fs, path::Path};
use weird_agrv2k::build::{BuildRequest, Project, build};

#[test]
#[ignore = "requires Yosys; creates the internal Q32 pin-clock hardware probe"]
fn build_pin_clock_hardware_probe() {
    build_probe(false);
}

#[test]
#[ignore = "requires Yosys; creates the internal Q32 PIN5-gated clock hardware probe"]
fn build_pin_gate_hardware_probe() {
    build_probe(true);
}

fn build_probe(gated: bool) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let input = fixtures.join("validation/ag32-clock-buffers-2026-12-09/source-pin");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(if gated {
        "q32-source-pin-gate0"
    } else {
        "q32-source-pin-clock"
    });
    fs::create_dir_all(&out).unwrap();
    for file in ["top.v", "board.pcf"] {
        fs::copy(input.join(file), out.join(file)).unwrap();
    }
    if gated {
        let text = fs::read_to_string(out.join("top.v"))
            .unwrap()
            .replace("input PIN_21,", "input PIN_21, input PIN_5,")
            .replace(".I(PIN_21),", ".I(PIN_21), .ENA(PIN_5),");
        fs::write(out.join("top.v"), text).unwrap();
        let mut pcf = fs::read_to_string(out.join("board.pcf")).unwrap();
        pcf.push_str("set_io PIN_5 PIN_5\n");
        fs::write(out.join("board.pcf"), pcf).unwrap();
    }
    let mut project = Project::new(&out, "AGRV2KQ32");
    project.sources.push(out.join("top.v"));
    project.pcf = Some(out.join("board.pcf"));
    project.top = Some("top".into());
    project.freq = Some(10.0); // CPU PLL; independent external source has a Hz budget.
    let mut req = BuildRequest::new(
        project,
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data"),
        out.join("tmp"),
    );
    req.seed = Some(1);
    req.cap = 0;
    req.attempt_timeout = Some(120.0);
    req.no_hard_carry = true;
    req.no_native_clock_enable = true;
    req.write_routed = Some(out.join("routed.json"));
    req.echo = true;
    for (key, value) in [
        ("AGRV2K_PIN_CLOCK0", "1"),
        ("AGRV2K_PIN_CLOCK_HZ", "500000"),
        ("AGRV2K_CLK_SEAM", "0"),
    ] {
        req.env.insert(key.into(), value.into());
    }
    if gated {
        req.env.insert("AGRV2K_PIN_ENABLE5".into(), "1".into());
    }
    let result = build(&req);
    if let Err(error) = &result {
        fs::write(out.join("build.log"), format!("{error:#}")).unwrap();
    }
    let result = result.unwrap();
    fs::write(out.join("build.log"), result.report.log.join("\n")).unwrap();
    assert_eq!(result.image.len(), 99_944);
    eprintln!("Q32 source pin-clock image: {}", result.output.display());
}
