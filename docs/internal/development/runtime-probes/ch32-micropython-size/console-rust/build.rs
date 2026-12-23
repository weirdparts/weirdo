fn main() {
    weird_board_config::configure().expect("invalid size-probe configuration");
    if let Some(stub) = std::env::var_os("CONSOLE_STUB") {
        println!("cargo:rustc-link-arg={}", stub.to_str().unwrap());
    }
    println!("cargo:rerun-if-env-changed=CONSOLE_STUB");
}
