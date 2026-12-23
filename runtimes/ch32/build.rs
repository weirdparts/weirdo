use std::{env, fs, path::PathBuf};

fn main() {
    weird_board_config::configure().expect("invalid board configuration");
    // QingKe's link.x has no C++ constructor tables; the sketch object needs them.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(
        out.join("weird-arduino.x"),
        "SECTIONS {\n  .init_array : ALIGN(4) {\n    PROVIDE_HIDDEN(__preinit_array_start = .);\n    KEEP(*(.preinit_array))\n    PROVIDE_HIDDEN(__preinit_array_end = .);\n    PROVIDE_HIDDEN(__init_array_start = .);\n    KEEP(*(SORT(.init_array.*)))\n    KEEP(*(.init_array))\n    PROVIDE_HIDDEN(__init_array_end = .);\n  } > FLASH\n} INSERT AFTER .rodata;\n",
    )
    .unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rustc-link-arg=-Tweird-arduino.x");
}
