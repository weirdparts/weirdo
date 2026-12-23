//! GPIO ownership and digital operations.
use crate::*;
use weird_hal::{
    chip::gpio,
    embedded_hal::digital::{InputPin, OutputPin, StatefulOutputPin},
};

pub(crate) enum Pin {
    Input(gpio::Input),
    Output(gpio::Output),
}
impl Pin {
    #[cfg(feature = "irq")]
    pub(crate) fn irq(
        &mut self,
        trigger: u32,
        callback: Option<crate::irq_callbacks::Callback>,
    ) -> Result<(), u32> {
        let Self::Input(pin) = self else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        let id = pin.id().bank() * 32 + pin.id().number() as usize;
        critical_section::with(|_| {
            pin.unlisten();
            crate::irq_callbacks::set(id, callback);
            if callback.is_some() {
                let trigger = [
                    gpio::Trigger::Falling,
                    gpio::Trigger::Rising,
                    gpio::Trigger::Low,
                    gpio::Trigger::High,
                    gpio::Trigger::Change,
                ][trigger as usize];
                pin.listen(trigger, |id| {
                    crate::irq_callbacks::dispatch(id.bank() * 32 + id.number() as usize)
                });
            }
        });
        Ok(())
    }
    pub fn read(&mut self) -> bool {
        match self {
            Self::Input(p) => p.is_high().unwrap(),
            Self::Output(p) => p.is_set_high().unwrap(),
        }
    }
    pub fn write(&mut self, high: bool) -> Result<(), u32> {
        let Self::Output(p) = self else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        if high {
            p.set_high().unwrap();
        } else {
            p.set_low().unwrap();
        }
        Ok(())
    }
}

#[cfg(feature = "irq")]
pub(crate) fn interrupts_set(enabled: bool) -> u32 {
    let previous = weird_hal::chip::runtime::disable_interrupts();
    if enabled {
        weird_hal::chip::runtime::enable_interrupts();
    }
    u32::from(previous)
}
