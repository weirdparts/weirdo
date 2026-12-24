use super::*;

/// Fabric clock: the PLL setting the open toolchain emits by default.
pub const CLOCK_HZ: u32 = 10_000_000;
/// Fabric clock of a design with USB: the controller does not receive
/// packets with a 10 MHz system clock.
pub const USB_CLOCK_HZ: u32 = 20_000_000;
/// The fastest system clock the processor is rated for.
pub const MAX_CLOCK_MHZ: u32 = 248;

/// Whether the PLL makes exactly `mhz`: from the 8 MHz crystal through a
/// 4 MHz comparison frequency, its oscillator runs at a multiple of 4 MHz
/// from 300 to 1250 MHz, and each output divides that by 2 to 128. The
/// feedback divider must also fit its 8-bit field.
pub fn pll_makes(mhz: u32) -> bool {
    pll_makes_all(&[mhz])
}

/// Whether one PLL oscillator makes every rate in `mhz`, each on its own output.
pub fn pll_makes_all(mhz: &[u32]) -> bool {
    (300..=1250).step_by(4).any(|vco: u32| {
        vco / 4 <= 256
            && mhz
                .iter()
                .all(|&f| f > 0 && vco.is_multiple_of(f) && (2..=128).contains(&(vco / f)))
    })
}
/// The PLL's oscillator with USB on: USB takes 60 MHz from it, so the fabric
/// clock must divide it too.
const USB_VCO_MHZ: u32 = 300;

/// The fastest system clock at which the processor reaches cores over its
/// bus. The bridges run at the system clock; on the board the slave passed
/// every check to 220 MHz and the master port to 210 MHz.
pub const BUS_MAX_MHZ: u32 = 200;

/// The fastest fabric clock whose processor bus answers without a wait state.
pub const WAITLESS_BUS_HZ: u32 = 25_000_000;

pub fn clock_hz(fabric: &Fabric) -> u32 {
    if let Some(mhz) = fabric.clock_mhz {
        mhz * 1_000_000
    } else if has_usb(fabric) {
        USB_CLOCK_HZ
    } else {
        CLOCK_HZ
    }
}

/// The cores' clock: `core_mhz`, or the system clock.
pub fn core_hz(fabric: &Fabric) -> u32 {
    if let Some(clock) = &fabric.external_clock {
        return clock.max_hz;
    }
    fabric
        .core_mhz
        .map_or_else(|| clock_hz(fabric), |mhz| mhz * 1_000_000)
}

pub(super) fn has_usb(fabric: &Fabric) -> bool {
    fabric
        .cores
        .values()
        .any(|core| core.core.as_deref() == Some("usb0"))
}

pub(super) fn check_clock(fabric: &Fabric) -> Result<()> {
    if let Some(clock) = &fabric.external_clock {
        ensure!(
            package_pin(&clock.pin)? == 21,
            "[fabric.external_clock] supports PIN21 only"
        );
        let buffer = clock.buffer.unwrap_or_default();
        ensure!(
            buffer <= 4,
            "[fabric.external_clock] buffer must be in 0..=4"
        );
        ensure!(
            clock.second_buffer.is_none() || clock.second.is_some(),
            "[fabric.external_clock] second_buffer requires an independent IO5 clock"
        );
        ensure!(
            clock.enable_mode.is_none() || clock.enable.is_some(),
            "[fabric.external_clock] enable_mode requires enable = \"IO5\""
        );
        if let Some(other) = clock.io5_buffer() {
            ensure!(
                other <= 4 && other != buffer,
                "[fabric.external_clock] second_buffer must be in 0..=4 and distinct from buffer"
            );
        }
        if let Some(hz) = clock.second_max_hz {
            ensure!(
                clock.second.is_some() && (1..=7_500_000).contains(&hz),
                "[fabric.external_clock] second_max_hz requires second = \"IO5\" and a rate in 1..=7500000"
            );
        }
        if let Some(second) = &clock.second {
            ensure!(
                clock.enable.is_none(),
                "IO5 cannot be both a clock and an enable"
            );
            ensure!(
                package_pin(second)? == 5,
                "the second external clock requires IO5"
            );
            ensure!(
                clock_hz(fabric) == 10_000_000,
                "two external clocks need a 10 MHz system clock, so remove usb0"
            );
        }
        if let Some(enable) = &clock.enable {
            ensure!(
                package_pin(enable)? == 5,
                "external clock enable supports IO5 only"
            );
        }
        ensure!(
            (1..=6_000_000).contains(&clock.max_hz),
            "[fabric.external_clock] max_hz must be 1..=6000000"
        );
        ensure!(
            fabric.core_mhz.is_none(),
            "external_clock and core_mhz cannot be combined"
        );
    }
    if let Some(core) = fabric.core_mhz {
        let system = clock_hz(fabric) / 1_000_000;
        if core > system {
            ensure!(
                !has_usb(fabric) && pll_makes_all(&[system, core]),
                "[fabric] core_mhz = {core}: a cores' clock faster than the {system} MHz system clock needs one PLL oscillator, a multiple of 4 MHz from 300 to 1024 MHz, that both divide by 2 to 128, and no usb0 core"
            );
        } else {
            ensure!(
                core > 0 && system.is_multiple_of(core),
                "[fabric] core_mhz = {core} must divide the {system} MHz system clock by a whole number, or be a faster rate the PLL makes beside it"
            );
        }
    }
    let Some(mhz) = fabric.clock_mhz else {
        return Ok(());
    };
    ensure!(
        mhz <= MAX_CLOCK_MHZ && pll_makes(mhz),
        "[fabric] clock_mhz = {mhz}: the PLL makes whole-MHz clocks up to {MAX_CLOCK_MHZ} MHz whose multiple by 2 to 128 is a multiple of 4 MHz from 300 to 1024 MHz"
    );
    if has_usb(fabric) {
        ensure!(
            mhz >= 20 && USB_VCO_MHZ.is_multiple_of(mhz),
            "[fabric] clock_mhz = {mhz} with usb0: USB needs a clock of at least 20 MHz that divides {USB_VCO_MHZ} MHz, such as 20, 25, 30, 50, 60, 100 or 150"
        );
    }
    Ok(())
}
