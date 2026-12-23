//! Behaviour carried over from the reference engine's source-to-image build tests (`test_build_e2e.py`,
//! `test_carry_cli_runtime.py`, `test_route_through_ownership_regression.py`):
//! the shipped `ag32-fabric` builds small designs to a full image.
//!
//! As in `fabric_builds.rs`, a stand-in `yosys` replays the synthesis recorded
//! under `tests/fixtures/parity/front_build/ladder/<design>/`, so everything
//! after Yosys runs without it. Rerun with `AGRV2K_RECORD_FABRIC=1` and Yosys
//! on `PATH` to re-record.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use weird_agrv2k::front::synth::{SYNTH_ENV_KEYS, which};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/parity/front_build/ladder")
        .join(name)
}

fn stand_in_yosys(dir: &Path) {
    let script = format!(
        r#"#!/bin/sh
key=$(env | grep -E '^({})=' | LC_ALL=C sort | cksum | cut -d' ' -f1)
recorded="$FABRIC_FIXTURE/synth-$key.json.gz"
if [ -n "$RECORD_YOSYS" ]; then
    "$RECORD_YOSYS" "$@" && gzip -9 -n -c "$AGRV2K_YOSYS_JSON" >"$recorded"
    exit
fi
[ -f "$recorded" ] || {{ echo "no recorded synthesis $recorded" >&2; exit 1; }}
gzip -dc "$recorded" >"$AGRV2K_YOSYS_JSON"
"#,
        SYNTH_ENV_KEYS
            .iter()
            .filter(|k| **k != "AGRV2K_YOSYS_JSON")
            .copied()
            .collect::<Vec<_>>()
            .join("|")
    );
    let path = dir.join("yosys");
    fs::write(&path, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

struct Built {
    /// The winning seed's build log.
    log: String,
    image: Vec<u8>,
}

/// Build `top.v` with `pcf` on `device` through `ag32-fabric`, seed 1, with
/// its device databases cached under `cache`.
fn build_design(
    name: &str,
    device: &str,
    top_v: &str,
    pcf: &str,
    sysclk_mhz: Option<u32>,
    cache: &Path,
) -> Built {
    let fixture = fixture(name);
    let record = std::env::var_os("AGRV2K_RECORD_FABRIC").is_some();
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("parity-ladder-{name}"));
    let _ = fs::remove_dir_all(&scratch);
    let work = scratch.join("design");
    let bin = scratch.join("bin");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&bin).unwrap();
    fs::write(work.join("top.v"), top_v).unwrap();
    fs::write(work.join("board.pcf"), pcf).unwrap();
    let request = serde_json::json!({
        "format": 1,
        "directory": work.to_string_lossy(),
        "sources": ["top.v"],
        "top": "top",
        "constraints": "board.pcf",
        "device": device,
        "sysclk_mhz": sysclk_mhz,
        "seed_waves": [[1]],
        "attempt_timeout": 120.0,
    });
    let request_path = work.join("request.json");
    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
    stand_in_yosys(&bin);

    let mut command = Command::new(env!("CARGO_BIN_EXE_ag32-fabric"));
    if record {
        let yosys = which("yosys").expect("recording needs yosys on PATH");
        command.env("RECORD_YOSYS", yosys);
        let _ = fs::remove_dir_all(&fixture);
        fs::create_dir_all(&fixture).unwrap();
    }
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let output = command
        .arg("build")
        .arg(&request_path)
        .arg("--data")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("data"))
        .env("PATH", path)
        .env("FABRIC_FIXTURE", &fixture)
        .env("XDG_CACHE_HOME", cache)
        .output()
        .unwrap();
    let log = fs::read_to_string(work.join("seed-1/build.log")).unwrap_or_default();
    assert!(
        output.status.success(),
        "{name} did not build:\n{}\n{log}",
        String::from_utf8_lossy(&output.stderr)
    );
    Built {
        log,
        image: fs::read(work.join("fabric.bin")).unwrap(),
    }
}

fn shared_cache() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("fabric-cache")
}

fn data_pips(log: &str) -> (usize, usize, usize) {
    let re =
        regex::Regex::new(r"data pips: (\d+) total, (\d+) mapped .*?, (\d+) unmapped").unwrap();
    let c = re
        .captures(log)
        .unwrap_or_else(|| panic!("no data pips line:\n{log}"));
    (
        c[1].parse().unwrap(),
        c[2].parse().unwrap(),
        c[3].parse().unwrap(),
    )
}

const COUNTER_V: &str = "module top(input clock, input reset, output led);
reg [12:0] count;
always @(posedge clock) count <= reset ? 13'd0 : count + 13'd1;
assign led = count[12];
endmodule
";

/// From test_build_e2e.py::test_build_verilog_to_bin and
/// test_carry_cli_runtime.py::test_fresh_cli_cache_loads_qualified_carry_sites
#[test]
fn counter_builds_with_the_qualified_carry_sites_loaded() {
    let cold = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-ladder-cold-cache");
    let _ = fs::remove_dir_all(&cold);
    let b = build_design(
        "counter",
        "AGRV2KQ32",
        COUNTER_V,
        "set_io led PIN_13\nset_io reset PIN_26\n",
        Some(10),
        &cold,
    );
    assert_eq!(b.image.len(), 99_944);
    let expected = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb/carry_qualified_sites.csv"),
    )
    .unwrap();
    let sites = String::from_utf8(expected.clone()).unwrap();
    assert_eq!(sites.lines().skip(1).filter(|l| !l.is_empty()).count(), 117);
    let devdbs: Vec<PathBuf> = fs::read_dir(cold.join("weird-agrv2k/devdb"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| p.join("carry_qualified_sites.csv"))
        .collect();
    assert!(!devdbs.is_empty(), "no device database was cached");
    for table in devdbs {
        assert_eq!(
            fs::read(&table).ok(),
            Some(expected.clone()),
            "{}",
            table.display()
        );
    }
    let _ = fs::remove_dir_all(&cold);
    let (_, _, unmapped) = data_pips(&b.log);
    assert_eq!(unmapped, 0);
}

/// From test_build_e2e.py::test_build_physical_pcf_combination
#[test]
fn physical_pcf_combination_builds_fully_mapped() {
    let b = build_design(
        "comb",
        "AGRV2KQ32",
        "module top(input a, input b, input c, input d, output o);\n  assign o = (a & b) | (c ^ d);\nendmodule\n",
        "set_io a PIN_26\nset_io b PIN_8\nset_io c PIN_9\nset_io d PIN_10\nset_io o PIN_13\n",
        None,
        &shared_cache(),
    );
    assert_eq!(b.image.len(), 99_944);
    assert_eq!(data_pips(&b.log).2, 0);
}

/// From test_build_e2e.py::test_build_physical_pcf_multilut_chain
#[test]
fn physical_pcf_multilut_chain_maps_every_pip() {
    let b = build_design(
        "multilut",
        "AGRV2KQ32",
        "module top(input a, input b, input c, input d, output o);
  wire ab_xor;
  wire cd_xor;
  (* keep *) LUT #(.K(4), .INIT(16'h6666)) u_ab (.I({2'b00, b, a}), .Q(ab_xor));
  (* keep *) LUT #(.K(4), .INIT(16'h6666)) u_cd (.I({2'b00, d, c}), .Q(cd_xor));
  (* keep *) LUT #(.K(4), .INIT(16'h8888)) u_both (.I({2'b00, cd_xor, ab_xor}), .Q(o));
endmodule
",
        "set_io a PIN_26\nset_io b PIN_8\nset_io c PIN_9\nset_io d PIN_10\nset_io o PIN_13\n",
        None,
        &shared_cache(),
    );
    assert_eq!(b.image.len(), 99_944);
    let (total, mapped, unmapped) = data_pips(&b.log);
    assert_eq!(total, mapped);
    assert!(total >= 2);
    assert_eq!(unmapped, 0);
}

const LFSR_FREEZE_V: &str = "module top (input clk);
  reg [35:0] state = 36'h0;
  wire fb = ~(state[35] ^ state[33] ^ state[3]);
  always @(posedge clk) state <= {state[34:0], fb};
  wire [7:0] live_taps;
  assign live_taps[0] = state[0];
  assign live_taps[1] = state[5];
  assign live_taps[2] = state[10];
  assign live_taps[3] = state[15];
  assign live_taps[4] = state[20];
  assign live_taps[5] = state[25];
  assign live_taps[6] = state[30];
  assign live_taps[7] = state[35];
  reg [6:0] freeze_ctr = 7'h0;
  reg frozen = 1'b0;
  reg [7:0] frozen_taps = 8'h0;
  always @(posedge clk) begin
    if (!frozen) begin
      if (freeze_ctr == 7'd64) begin
        frozen_taps <= live_taps;
        frozen <= 1'b1;
      end else begin
        freeze_ctr <= freeze_ctr + 1'b1;
      end
    end
  end
  (* keep *) MCU_DOUT mcu_h0(.DOUT(frozen_taps[0]));
  (* keep *) MCU_DOUT mcu_h1(.DOUT(frozen_taps[1]));
  (* keep *) MCU_DOUT mcu_h2(.DOUT(frozen_taps[2]));
  (* keep *) MCU_DOUT mcu_h3(.DOUT(frozen_taps[3]));
  (* keep *) MCU_DOUT mcu_h4(.DOUT(frozen_taps[4]));
  (* keep *) MCU_DOUT mcu_h5(.DOUT(frozen_taps[5]));
  (* keep *) MCU_DOUT mcu_h6(.DOUT(frozen_taps[6]));
  (* keep *) MCU_DOUT mcu_h7(.DOUT(frozen_taps[7]));
endmodule
";

/// From test_route_through_ownership_regression.py::test_lfsr_freeze_capture_builds_without_route_through_ownership_collision
#[test]
fn lfsr_freeze_capture_builds_without_ownership_collision() {
    let b = build_design(
        "lfsr_freeze",
        "AGRV2KQ32",
        LFSR_FREEZE_V,
        "",
        None,
        &shared_cache(),
    );
    assert_eq!(b.image.len(), 99_944);
    assert!(!b.log.contains("BitOwnershipError"));
    assert!(!b.log.contains("core_logic and route_through"));
}
