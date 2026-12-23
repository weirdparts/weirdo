use super::*;
use crate::options::Options;
use serde_json::json;

#[test]
fn refusals() {
    let mut options = Options::new();
    options.set("AGRV2K_Q32_PULLUP", " pin_8 ,PIN_2");
    assert!(
        pull_ups(&options)
            .unwrap_err()
            .to_string()
            .contains("no pad cells are known for PIN_2")
    );
    options.set("AGRV2K_Q32_USB_DIVIDER", "128");
    let mut image = vec![0u8; 99936];
    assert!(
        usb_clock(&mut image, &options)
            .unwrap_err()
            .to_string()
            .contains("out of range")
    );
    options.set("AGRV2K_Q32_PLL_OSC", "-1");
    assert!(pll_from_oscillator(&mut image, &options).is_err());
    let cell = |bel: &str| json!({"type": "GENERIC_IOB", "attributes": {"NEXTPNR_BEL": bel}});
    let doc = json!({"modules": {"top": {"cells": {"a": cell("X20Y13_IPAD2"), "b": cell("X20Y13_OPAD2")}}}});
    assert!(
        pad_roles(&doc)
            .unwrap_err()
            .to_string()
            .contains("PIN_8 is used as both input and output")
    );
    let doc = json!({"modules": {"top": {"cells": {"a": cell("X5Y5_IPAD0")}}}});
    assert!(
        pad_roles(&doc)
            .unwrap_err()
            .to_string()
            .contains("is not a characterized")
    );
    let doc = json!({"modules": {"top": {"cells": {"a": cell("X20Y13_IO1")}}}});
    assert!(
        pad_roles(&doc)
            .unwrap_err()
            .to_string()
            .contains("pad bel kind IO")
    );
    assert_eq!(pull_up_cell("PIN_27"), (57, 0));
}
