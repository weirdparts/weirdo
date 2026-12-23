use weird_board_config::{ag32::*, fabric::IMAGE_BYTES};

fn main() {
    weird_board_config::configure().expect("invalid Diretta loader configuration");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("layout.rs"), format!(
        "const RAM: Layout = Layout {{ program: {SRAM_START}, limit: {}, fabric: {FABRIC_STAGE}, fabric_size: {IMAGE_BYTES}, persistent: false }};
         const FLASH: Layout = Layout {{ program: {USB_APP}, limit: {}, fabric: {USB_FABRIC}, fabric_size: {IMAGE_BYTES}, persistent: true }};
         const RECORD_ADDRESS: u32 = {USB_RECORD};
         const CAPACITY: u32 = {FLASH_SIZE};",
        FABRIC_STAGE - SRAM_START, USB_RECORD - USB_APP
    )).unwrap();
}
