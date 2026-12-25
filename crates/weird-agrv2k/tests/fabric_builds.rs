//! End-to-end builds with the shipped `ag32-fabric` and the committed data.
//!
//! Each directory in `tests/fixtures/fabric` is a design as weirdo writes it
//! (`top.v`, `board.pcf`), its build request, the Yosys
//! output for every synthesis the build runs (`synth-<key>.json.gz`, keyed by
//! the synthesis environment) and the image it must build to. A stand-in
//! `yosys` replays the recorded synthesis, so everything after Yosys runs
//! without it: the netlist passes, device database, packing, placement,
//! routing, timing, checks and bit generation.
//!
//! When a change is meant to change images, rerun with `AGRV2K_RECORD_FABRIC=1`
//! and Yosys on `PATH`: synthesis runs for real and the recordings and hashes
//! are rewritten. Check the new images on the board before committing them.

#![cfg(unix)]

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use weird_agrv2k::front::synth::{SYNTH_ENV_KEYS, which};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric")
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

fn find(dir: &Path, end: &str) -> PathBuf {
    let paths = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    paths
        .filter(|path| path.to_string_lossy().ends_with(end))
        .max()
        .unwrap()
}

/// Each slice has its own place, and every net connects known cells.
fn check_layout(name: &str, layout: &serde_json::Value) {
    let cells = layout["cells"].as_array().unwrap();
    let mut places = std::collections::BTreeSet::new();
    for cell in cells.iter().filter(|cell| cell[1] == "GENERIC_SLICE") {
        assert!(
            places.insert(
                cell.as_array().unwrap()[2..]
                    .iter()
                    .map(|n| n.as_i64())
                    .collect::<Vec<_>>()
            ),
            "{name}: {cell}"
        );
    }
    assert!(!places.is_empty(), "{name}: no logic");
    // Every cell is in a tile that has its kind.
    let wires = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb/wires.csv");
    let wires = fs::read_to_string(wires).unwrap();
    let tiles: std::collections::BTreeMap<(i64, i64), &str> = wires
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<&str> = line.split(',').collect();
            ((row[4].parse().unwrap(), row[5].parse().unwrap()), row[3])
        })
        .collect();
    let at = |x: &serde_json::Value, y: &serde_json::Value| {
        let place = (x.as_i64().unwrap(), y.as_i64().unwrap());
        *tiles.get(&place).unwrap_or(&"none")
    };
    for cell in cells {
        let tile = at(&cell[2], &cell[3]);
        let fits = match cell[1].as_str().unwrap() {
            "GENERIC_SLICE" => tile == "LogicTILE",
            "ALTA_BRAM9K" => tile == "BramTILE",
            "GENERIC_IOB" => tile == "IOTILE",
            _ => !matches!(tile, "LogicTILE" | "BramTILE" | "none"),
        };
        assert!(fits, "{name}: {cell} is in {tile}");
    }
    for net in layout["nets"].as_array().unwrap() {
        let ends = net["to"].as_array().unwrap().iter().map(|to| &to[0]);
        for cell in ends.chain([&net["from"][0]]) {
            assert!(cell.as_u64().unwrap() < cells.len() as u64, "{name}: {net}");
        }
        // The steps to each end follow each other from the net's start.
        let place = |cell: &serde_json::Value| {
            let cell = &cells[cell.as_u64().unwrap() as usize];
            (cell[2].clone(), cell[3].clone())
        };
        for to in net["to"].as_array().unwrap() {
            let (from, end) = (place(&net["from"][0]), place(&to[0]));
            let mut here = from.clone();
            for index in to[3].as_array().unwrap() {
                let step = &net["route"][index.as_u64().unwrap() as usize];
                assert_ne!(at(&step[2], &step[3]), "none", "{name}: {step}");
                let start = (step[0].clone(), step[1].clone());
                // One connection can have several ends.
                assert!(
                    start == here || (here == end && start == from),
                    "{name}: {net}"
                );
                here = (step[2].clone(), step[3].clone());
            }
            assert_eq!(here, end, "{name}: {net}");
        }
    }
}

/// The same places with the same time to spare but for rounding. A moved LUT
/// input can count as part of the wire's delay or of the cell's.
fn same(a: &serde_json::Value, b: &serde_json::Value) {
    let by_name = |layout: &serde_json::Value| {
        let cells = layout["cells"].as_array().unwrap().clone();
        let mut ends = std::collections::BTreeMap::new();
        for net in layout["nets"].as_array().unwrap() {
            for to in net["to"].as_array().unwrap() {
                let cell = &cells[to[0].as_u64().unwrap() as usize];
                let times: &mut Vec<_> = ends.entry(format!("{} {cell}", net["name"])).or_default();
                times.push(to[2].as_f64());
                times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
        }
        ends
    };
    let (a, b) = (by_name(a), by_name(b));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    let mut wrong = Vec::new();
    for ((name, a), b) in a.iter().zip(b.values()) {
        let close = a.iter().zip(b).all(|times| match times {
            (Some(a), Some(b)) => (a - b).abs() < 0.003,
            (a, b) => a == b,
        });
        if !close {
            wrong.push(format!("{name}: {a:?} {b:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(8)]
    );
}

fn builds_to_recorded_image(name: &str) {
    let fixture = fixture(name);
    let record = std::env::var_os("AGRV2K_RECORD_FABRIC").is_some();
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fabric-{name}"));
    let _ = fs::remove_dir_all(&scratch);
    let work = scratch.join("design");
    let bin = scratch.join("bin");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let mut request: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.join("request.json")).unwrap()).unwrap();
    fs::copy(fixture.join("top.v"), work.join("top.v")).unwrap();
    if let Some(pcf) = request["constraints"].as_str() {
        fs::copy(fixture.join(pcf), work.join(pcf)).unwrap();
    }
    request["directory"] = work.to_string_lossy().into_owned().into();
    let request_path = work.join("request.json");
    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
    stand_in_yosys(&bin);

    let mut command = Command::new(env!("CARGO_BIN_EXE_ag32-fabric"));
    // A developer's source-engine override would bypass the replay wrapper
    // on PATH and run a different synthesis, even in a golden-image test.
    command
        .env_remove("AG32_FABRIC_YOSYS")
        .env_remove("RECORD_YOSYS");
    if record {
        let yosys = which("yosys").expect("recording needs yosys on PATH");
        command.env("RECORD_YOSYS", yosys);
        for old in fs::read_dir(&fixture).unwrap() {
            let old = old.unwrap().path();
            if old.to_string_lossy().ends_with(".json.gz") {
                fs::remove_file(old).unwrap();
            }
        }
    }
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    // Keep the routed netlist, as tools that read the layout again do.
    let (kept, attempts) = (scratch.join("kept"), scratch.join("attempts"));
    #[cfg(unix)]
    if matches!(name, "wusbo" | "wuart" | "masked18") {
        fs::create_dir_all(work.join("seed-1")).unwrap();
        fs::create_dir_all(&kept).unwrap();
        std::os::unix::fs::symlink(&kept, work.join("seed-1/tmp")).unwrap();
        command.env("AG32_FABRIC_REPLAY_DIR", &attempts);
    }
    let output = command
        .arg("build")
        .arg(&request_path)
        .arg("--data")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("data"))
        .env("PATH", path)
        .env("FABRIC_FIXTURE", &fixture)
        .env(
            "XDG_CACHE_HOME",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("fabric-cache"),
        )
        .output()
        .unwrap();
    let log = fs::read_to_string(work.join("seed-1/build.log")).unwrap_or_default();
    assert!(
        output.status.success(),
        "{name} did not build:\n{}\n{log}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image = fs::read(work.join("fabric.bin")).unwrap();
    assert_eq!(image.len(), 99_944, "{name}: image size");
    let layout: serde_json::Value =
        serde_json::from_slice(&fs::read(work.join("layout.json")).unwrap()).unwrap();
    check_layout(name, &layout);
    if kept.exists() {
        let run = fs::read_dir(&kept).unwrap().next().unwrap().unwrap().path();
        let routed = find(&run, ".validated-routed.json");
        let again = weird_agrv2k::layout::read(&routed, &find(&attempts, ".meta.json")).unwrap();
        same(&layout, &again);
    }
    // These four builds have matching vendor controls for the full pad frame.
    if matches!(
        name,
        "l64-padfree" | "l100-padfree" | "l64-top-pair" | "l100-top-pair"
    ) {
        let compressed = fs::read(fixture.join("supra.bin")).unwrap();
        let reference = weird_agrv2k::lzw::decode(&compressed[8..]).unwrap();
        assert_eq!(image[..8], compressed[..8]);
        assert_eq!(image[8..121], reference[..113], "{name}: pad control bytes");
        let db = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb/pips_io.csv");
        let fields = weird_agrv2k::csv::Table::read(&db).unwrap();
        assert_eq!(fields.rows().count(), 9506);
        // These X14 and bottom boundary cells are outside pips_io.csv. Check the
        // inactive and active slots against each original vendor image.
        for (byte, mask) in [
            (99105, 4),
            (99569, 4),
            (97692, 128),
            (98156, 128),
            (98155, 192),
            (97691, 192),
            (545, 64),
            (546, 128),
            (1009, 64),
            (1010, 128),
            (2169, 192),
            (2170, 128),
            (2633, 192),
            (2634, 128),
        ] {
            assert_eq!(
                image[8 + byte] & mask,
                reference[byte] & mask,
                "{name}: boundary at {byte}"
            );
        }
        for row in fields.rows() {
            let byte: usize = row.req("byte").unwrap().parse().unwrap();
            let mask: u8 = row.req("mask").unwrap().parse().unwrap();
            assert_eq!(
                image[8 + byte] & mask,
                reference[byte] & mask,
                "{name}: I/O byte {byte}, mask {mask}"
            );
        }
    }
    if name.ends_with("-mixed-bank")
        || name.starts_with("l64-left-")
        || name.starts_with("l100-left-")
    {
        let fields = weird_agrv2k::csv::Table::read(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb/pips_io.csv"),
        )
        .unwrap();
        let mut checked = 0;
        for row in fields.rows().filter(|r| r.s("x") == "0" && r.s("y") == "4") {
            let Some(bank) = row.s("mux").strip_prefix("CFG_IOMUX") else {
                continue;
            };
            let sel = row.s("sel").parse::<usize>().unwrap();
            let slot = sel / 7;
            // Only the first four banks unpark. The other two and both
            // unused slots stay at the vendor idle setting.
            let driven = bank.parse::<usize>().unwrap() < 4
                && slot < 4
                && (name.ends_with("-mixed-bank") || matches!(slot, 0 | 3));
            let expected = if sel % 7 == 6 {
                !driven
            } else {
                driven && bank == "0" && [[1, 5], [8, 11], [17, 18], [21, 25]][slot].contains(&sel)
            };
            let byte = row.s("byte").parse::<usize>().unwrap();
            let mask = row.s("mask").parse::<u8>().unwrap();
            assert_eq!(
                image[8 + byte] & mask != 0,
                expected,
                "{name}: CFG_IOMUX{bank}[{sel}]"
            );
            checked += 1;
        }
        assert_eq!(checked, 6 * 6 * 7);
    }
    if name == "bank-gate-1234" {
        // Reuse the synthesized netlist and seed. Only the gate's sample
        // mode and the image CRC may change, even with all four RAMs active.
        request["pin_clock_enable_mode"] = "combinational".into();
        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
        fs::remove_file(work.join("fabric.bin")).unwrap();
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let direct = fs::read(work.join("fabric.bin")).unwrap();
        assert_eq!(image.len(), direct.len());
        let crc = image.len() - 4;
        let mut expected = image[..crc].to_vec();
        assert_ne!(expected[8 + 66170] & 0x10, 0);
        expected[8 + 66170] &= !0x10;
        assert!(direct[..crc] == expected);
        assert_ne!(direct[crc..], image[crc..]);
    }
    let digest: String = Sha256::digest(&image)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if record {
        fs::write(fixture.join("fabric.sha256"), format!("{digest}\n")).unwrap();
    } else {
        let expected = fs::read_to_string(fixture.join("fabric.sha256")).unwrap();
        assert_eq!(digest, expected.trim(), "{name}: the image changed");
    }
}

/// USB clock from the PLL and the oscillator trimmed from USB frames.
#[test]
fn usb_serial() {
    builds_to_recorded_image("wusbo");
}

/// Processor UART lanes and pad pull-ups.
#[test]
fn uart_lanes() {
    builds_to_recorded_image("wuart");
}

/// Cores on the second clock line, the analog blocks and a timing target.
#[test]
fn analog_two_clocks() {
    builds_to_recorded_image("wadcs");
}

/// A bus-master copier through the processor's AHB slave port.
#[test]
fn bus_master_copier() {
    builds_to_recorded_image("wcp1");
}

/// Registered write ingress and native nine-bit lane masks in one x18 block.
#[test]
fn masked_ram_registered_ingress() {
    builds_to_recorded_image("masked18");
}

/// First masked writes preserve the initialized nine-bit companion lane at 20 MHz.
#[test]
fn initialized_masked_ram_at_20_mhz() {
    builds_to_recorded_image("maskedinit18");
}

/// Single unconstrained array with direct registered word-to-bus readout.
#[test]
fn direct_ram_automatic_site() {
    builds_to_recorded_image("direct18");
}

/// Ordinary 512 x 16 full-word memory padded into one native x18 array.
#[test]
fn word16_single_array() {
    builds_to_recorded_image("word16");
}

#[test]
fn write_first_full_word() {
    builds_to_recorded_image("writefirst18");
}

#[test]
fn no_change_full_word() {
    builds_to_recorded_image("hold18");
}

/// Independent physical B writes and synchronous A reads at 20 MHz.
#[test]
fn dual_port_read_old_word() {
    builds_to_recorded_image("sdp18");
}

/// The later write in a single clocked process wins on equal addresses.
#[test]
fn dual_port_two_writes_b_last() {
    builds_to_recorded_image("twowrite18");
}

#[test]
fn dual_port_two_writes_a_last() {
    builds_to_recorded_image("twowrite18-reverse");
}

/// Two independent nine-bit write enables on B, synchronous read on A.
#[test]
fn masked_port_b_writes() {
    builds_to_recorded_image("sdpmask18");
}

/// Both active physical RAM ports follow the faster fabric core clock.
#[test]
fn dual_port_core_clock() {
    builds_to_recorded_image("core-sdp18");
}

/// Ordinary Verilog inference also admits the qualified core-clock profile.
#[test]
fn inferred_dual_port_core_clock() {
    builds_to_recorded_image("core-inferred18");
}

/// Each first partial B write preserves the initialized companion lane.
#[test]
fn initialized_port_b_lane_writes() {
    builds_to_recorded_image("sdpmaskinit18");
}

#[test]
fn pad_free_l64_counter() {
    builds_to_recorded_image("l64-padfree");
}

#[test]
fn pad_free_l100_split_clock_counter() {
    builds_to_recorded_image("l100-padfree");
}

#[test]
fn four_l48_left_outputs() {
    builds_to_recorded_image("l48-left-quad");
}

#[test]
fn l48_complementary_processor_outputs() {
    builds_to_recorded_image("l48-left-complement");
}

#[test]
fn large_package_top_pair_l64() {
    builds_to_recorded_image("l64-top-pair");
}

#[test]
fn large_package_top_pair_l100() {
    builds_to_recorded_image("l100-top-pair");
}

#[test]
fn large_package_top_bank_l64() {
    builds_to_recorded_image("l64-top-bank");
}

#[test]
fn large_package_top_bank_l100() {
    builds_to_recorded_image("l100-top-bank");
}

#[test]
fn large_package_left_mixed_l64() {
    builds_to_recorded_image("l64-mixed-bank");
}

#[test]
fn large_package_left_complement_l64() {
    builds_to_recorded_image("l64-left-complement");
}

#[test]
fn large_package_left_mixed_l100() {
    builds_to_recorded_image("l100-mixed-bank");
}

#[test]
fn large_package_left_complement_l100() {
    builds_to_recorded_image("l100-left-complement");
}

#[test]
fn large_package_ring_l64() {
    builds_to_recorded_image("l64-ring");
}

#[test]
fn large_package_ring_l100() {
    builds_to_recorded_image("l100-ring");
}

#[test]
fn large_package_inputs_l64() {
    builds_to_recorded_image("l64-inputs");
}

#[test]
fn large_package_inputs_l100() {
    builds_to_recorded_image("l100-inputs");
}

#[test]
fn large_package_sampled_inputs_l64() {
    builds_to_recorded_image("l64-sampled");
}

#[test]
fn large_package_enabled_l64_bidir() {
    builds_to_recorded_image("l64-bidir");
}

#[test]
fn large_package_enabled_l100_tristate() {
    builds_to_recorded_image("l100-tristate");
}

#[test]
fn external_clock_q32_pin_all() {
    builds_to_recorded_image("q32-pin-all");
}

#[test]
fn external_clock_q32_gate_all() {
    builds_to_recorded_image("q32-gate-all");
}

#[test]
fn external_clock_q32_pin_auto() {
    builds_to_recorded_image("q32-pin-auto");
}

#[test]
fn external_memory_pin_sdp18() {
    builds_to_recorded_image("pin-sdp18");
}

#[test]
fn external_memory_gate_sdp18() {
    builds_to_recorded_image("gate-sdp18");
}

#[test]
fn external_memory_pin_always18() {
    builds_to_recorded_image("pin-always18");
}

#[test]
fn external_memory_pin_split18() {
    builds_to_recorded_image("pin-split18");
}

#[test]
fn external_memory_gate_split18() {
    builds_to_recorded_image("gate-split18");
}

#[test]
fn external_memory_pin_reverse_split18() {
    builds_to_recorded_image("pin-reverse-split18");
}

#[test]
fn external_memory_gate_reverse_split18() {
    builds_to_recorded_image("gate-reverse-split18");
}

#[test]
fn external_dual_pin_write() {
    builds_to_recorded_image("dual-pin-write");
}

#[test]
fn external_dual_pin_read() {
    builds_to_recorded_image("dual-pin-read");
}

#[test]
fn external_dual_pin_burst() {
    builds_to_recorded_image("dual-pin-burst");
}

#[test]
fn external_dual_pin_registers() {
    builds_to_recorded_image("dual-pin-registers");
}

#[test]
fn external_dual_site_y1_write() {
    builds_to_recorded_image("dual-site-y1-write");
}

#[test]
fn external_dual_site_y1_read() {
    builds_to_recorded_image("dual-site-y1-read");
}

#[test]
fn external_dual_site_y2_write() {
    builds_to_recorded_image("dual-site-y2-write");
}

#[test]
fn external_dual_site_y2_read() {
    builds_to_recorded_image("dual-site-y2-read");
}

#[test]
fn external_dual_site_y3_write() {
    builds_to_recorded_image("dual-site-y3-write");
}

#[test]
fn external_dual_site_y3_read() {
    builds_to_recorded_image("dual-site-y3-read");
}

#[test]
fn external_bank_14() {
    builds_to_recorded_image("bank-14");
}

#[test]
fn external_bank_123() {
    builds_to_recorded_image("bank-123");
}

#[test]
fn external_bank_1234() {
    builds_to_recorded_image("bank-1234");
}

#[test]
fn external_bank_gate_1234() {
    builds_to_recorded_image("bank-gate-1234");
}

#[test]
fn external_split_bank_good() {
    builds_to_recorded_image("split-bank-good");
}

#[test]
fn external_split_bank_reverse() {
    builds_to_recorded_image("split-bank-reverse");
}

#[test]
fn external_split_bank_gate() {
    builds_to_recorded_image("split-bank-gate");
}

#[test]
fn external_split_bank_sysread() {
    builds_to_recorded_image("split-bank-sysread");
}

#[test]
fn external_mixed_sys_12() {
    builds_to_recorded_image("mixed-sys-12");
}

#[test]
fn external_mixed_sys_1234() {
    builds_to_recorded_image("mixed-sys-1234");
}

#[test]
fn external_mixed_gate_2143() {
    builds_to_recorded_image("mixed-gate-2143");
}

#[test]
fn external_mixed_dual_1234() {
    builds_to_recorded_image("mixed-dual-1234");
}

#[test]
fn external_mixed_fan_123() {
    builds_to_recorded_image("mixed-fan-123");
}

#[test]
fn external_mixed_fold_123() {
    builds_to_recorded_image("mixed-fold-123");
}

#[test]
fn three_clock_registers() {
    builds_to_recorded_image("tri-counter");
}

#[test]
fn three_clock_system_to_pin21_to_pin5() {
    builds_to_recorded_image("tri-forward");
}

#[test]
fn three_clock_system_to_pin5_to_pin21() {
    builds_to_recorded_image("tri-reverse");
}
