//! Pad mode changes for drivers whose pins are chosen at run time. Callers own
//! the pad through its `Peri` token; this only rewrites its 4-bit CFG field.
use crate::pac;

/// Analog input: digital input path disconnected.
pub(crate) const ANALOG: u32 = 0b0000;
/// Alternate-function push-pull output, 50 MHz.
pub(crate) const AF_PUSH_PULL: u32 = 0b1011;
/// General-purpose push-pull output, 50 MHz.
pub(crate) const OUTPUT_PUSH_PULL: u32 = 0b0011;
/// Floating input.
pub(crate) const INPUT_FLOATING: u32 = 0b0100;
/// Input with the pull selected by OUTDR.
#[cfg_attr(not(feature = "uart"), allow(dead_code))]
pub(crate) const INPUT_PULL: u32 = 0b1000;

pub(crate) fn configure(pad: u8, cfg: u32) {
    let gpio = pac::GPIO(usize::from(pad / 32));
    let pin = u32::from(pad % 32);
    let shift = (pin % 8) * 4;
    let set = |bits: u32| bits & !(0xf << shift) | cfg << shift;
    critical_section::with(|_| match pin / 8 {
        0 => gpio.cfglr().modify(|w| w.0 = set(w.0)),
        1 => gpio.cfghr().modify(|w| w.0 = set(w.0)),
        _ => gpio.cfgxr().modify(|w| w.0 = set(w.0)),
    });
}

/// Select the pull-up (true) or pull-down of an input configured with
/// `INPUT_PULL`; for an output, the driven level.
pub(crate) fn pull_up(pad: u8, up: bool) {
    let gpio = pac::GPIO(usize::from(pad / 32));
    let bit = 1 << (pad % 32);
    critical_section::with(|_| {
        gpio.outdr()
            .modify(|w| w.0 = if up { w.0 | bit } else { w.0 & !bit })
    });
}
