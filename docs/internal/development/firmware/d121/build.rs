fn main() {
    if std::env::var_os("CARGO_FEATURE_FLASH_INSPECT").is_some() {
        let resolved = if let Some(path) = std::env::var_os("WEIRDO_CONFIG") {
            toml::from_str::<weird_board_config::Resolved>(
                &std::fs::read_to_string(path).expect("read resolved board"),
            )
            .expect("parse resolved board")
        } else {
            let directory =
                std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
            let (root, project) = weird_board_config::discover(&directory).unwrap();
            let (_, environment) = project
                .select(std::env::var("WEIRDO_ENV").ok().as_deref())
                .unwrap();
            weird_board_config::resolve(&root, &environment).unwrap()
        };
        assert_eq!(
            resolved.board,
            weird_board_config::Board::parse(weird_board_config::Q343).unwrap(),
            "factory flash inspector is restricted to the Q343 wiring"
        );
    }
    weird_board_config::configure().expect("invalid board/build configuration");
}
