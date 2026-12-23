fn main() {
    println!("cargo:rerun-if-env-changed=WEIRD_STARTUP_TRACE");
    println!("cargo:rustc-check-cfg=cfg(weird_startup_trace)");
    if std::env::var("WEIRD_STARTUP_TRACE").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=weird_startup_trace");
    }
    println!("cargo:rustc-check-cfg=cfg(weird_boot_recovery)");
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "none" {
        weird_board_config::configure().expect("invalid board configuration");
    }
}
