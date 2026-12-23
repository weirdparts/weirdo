#![no_std]
#![forbid(unsafe_code)]
//! Application code shared by the host demo and future board examples.

use weird_hal::embedded_hal::digital::OutputPin;
use weird_hal::embedded_hal_async::delay::DelayNs;

/// Emit one high/low pulse using an async delay.
///
/// GPIO writes are synchronous, while both waits yield to the executor. Boards
/// with active-low LEDs should adapt their pin polarity in the board crate.
/// Dropping this future during the first delay can leave the pin high; this is
/// a blink example, not an actuator driver with cancellation cleanup.
pub async fn pulse<P: OutputPin, D: DelayNs>(
    pin: &mut P,
    delay: &mut D,
    half_period_ms: u32,
) -> Result<(), P::Error> {
    pin.set_high()?;
    delay.delay_ms(half_period_ms).await;
    pin.set_low()?;
    delay.delay_ms(half_period_ms).await;
    Ok(())
}
