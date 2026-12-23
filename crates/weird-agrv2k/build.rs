#[path = "src/q32/lane_order.rs"]
mod lane_order;

fn main() {
    println!("cargo:rerun-if-changed=src/q32/lane_order.rs");
    let mut sorted = lane_order::MCU_LANE_PIPS.to_vec();
    sorted.sort_unstable();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("lane_pips.rs"), format!("&{sorted:?}")).unwrap();

    println!("cargo:rerun-if-env-changed=WEIRD_AGRV2K_YOSYS");
    if std::env::var_os("CARGO_FEATURE_YOSYS").is_none() {
        return;
    }
    let dir = std::env::var("WEIRD_AGRV2K_YOSYS").expect(
        "the yosys feature links the libraries toolchains/yosys/build.sh builds; set WEIRD_AGRV2K_YOSYS to its output",
    );
    println!("cargo:rerun-if-changed={dir}/lib");
    println!("cargo:rustc-link-search=native={dir}/lib");
    // Yosys passes register themselves from static constructors.
    println!("cargo:rustc-link-lib=static:+whole-archive,-bundle=weird_yosys");
    for lib in ["yosys-abc", "fmt", "tcl8.6", "z"] {
        println!("cargo:rustc-link-lib=static:-bundle={lib}");
    }
    println!("cargo:rustc-link-lib=c++");
}
