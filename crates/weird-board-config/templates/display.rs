
use super::hal;
use hal::chip::{{
    display::{{ClockPhase, Output, Timing}},
    gpio,
}};

{timing}

pub const CLOCK_PHASE: ClockPhase = ClockPhase::Degrees{phase};

pub struct PanelPins {{
    pub rgb: Output,
    pub backlight: Backlight,
}}

pub fn try_take(pins: &mut gpio::Pins) -> Option<PanelPins> {{
    use gpio::Port;
    if !pins.is_available({backlight}) || !(0..{pin_count}).all(|next| pins.is_available(Port::D, {route_pin})) {{
        return None;
    }}
    take(pins)
}}

/// One-shot setup. Use `try_take` to keep reservations unchanged on failure.
pub fn take(pins: &mut gpio::Pins) -> Option<PanelPins> {{
    use gpio::{{Level, Port}};
    let backlight = pins.take({backlight})?;
    let mut next = 0u8;
    let selected: [Option<gpio::Pin>; {pin_count}] = core::array::from_fn(|_| {{
        let number = {route_pin};
        next += 1;
        pins.take(Port::D, number)
    }});
    let backlight = backlight.into_output(Level::{off_level});
    if selected.iter().any(Option::is_none) {{ return None; }}
    Some(PanelPins {{
        rgb: Output::{route}(selected.map(Option::unwrap)),
        backlight: Backlight(backlight),
    }})
}}
