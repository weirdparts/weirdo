use weird_board_config::ch32::Package;

const BOTH: &[Package] = &[Package::Qfn28, Package::Lqfp48];
const LQFP48: &[Package] = &[Package::Lqfp48];

/// C ABI symbol prefixes, the `runtimes/ch32` feature that implements them and
/// the parts offering it. The runtime is built with only the groups the linked
/// sketch calls; a new group needs one row here and its Cargo feature. Calls to
/// a group a part does not offer keep their WEIRD_NOT_SUPPORTED stub.
pub(super) const FFI_FEATURES: &[(&str, &str, &[Package])] = &[
    ("weird_adc_", "analog", BOTH),
    ("weird_pwm_", "analog", BOTH),
    ("weird_gpio_irq", "irq", BOTH),
    ("weird_interrupts_set", "irq", BOTH),
    ("weird_storage_", "storage", BOTH),
    ("weird_opamp_", "analog-front", BOTH),
    ("weird_comparator_", "analog-front", BOTH),
    ("weird_touchkey_", "analog-front", BOTH),
    ("weird_i2c_", "i2c", LQFP48),
    ("weird_i2c_target_", "i2c-target", LQFP48),
    ("weird_spi_", "spi", LQFP48),
    // Board-driven as well when `[usb]` lists HID reports or MIDI; see board_features.
    ("weird_usb_hid_", "usb-hid", BOTH),
    ("weird_usb_midi_", "usb-midi", BOTH),
    ("weird_usbpd_", "pd-sink", BOTH),
    // The board's `[pioc]` supplies the pins and reserves the SRAM.
    ("weird_pioc_", "pioc", BOTH),
];
