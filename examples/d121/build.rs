fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        weird_board_config::configure().expect("invalid board/build configuration");
    }
}
