fn main() {
    let board = weird_board_config::Board::parse(weird_board_config::Q343).unwrap();
    let resolved = weird_board_config::Resolved {
        board,
        boot: "d121-rom-sram".into(),
        runtime: "embassy".into(),
        memory: Default::default(),
        flash: None,
        linker_script: None,
        fabric: None,
    };
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(
        out.join("board.rs"),
        weird_board_config::generate::board_source(&resolved, false).unwrap(),
    )
    .unwrap();
}
