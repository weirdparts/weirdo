//! Unconfigured UART tokens, separate from the reserved runtime console.
use super::{Console, Platform};
use crate::*;
use weird_hal::chip::{gpio, uart};

/// A UART controller transferred from board startup, without claiming its pins.
pub enum UartInstance {
    /// UART0, when it is not the configured console.
    Uart0(uart::Instance<0>),
    /// UART1.
    Uart1(uart::Instance<1>),
    /// UART2.
    Uart2(uart::Instance<2>),
    /// UART3.
    Uart3(uart::Instance<3>),
}
macro_rules! instance {
    ($n:literal, $variant:ident) => {
        impl From<uart::Instance<$n>> for UartInstance {
            fn from(value: uart::Instance<$n>) -> Self {
                Self::$variant(value)
            }
        }
    };
}
instance!(0, Uart0);
instance!(1, Uart1);
instance!(2, Uart2);
instance!(3, Uart3);

impl UartInstance {
    fn index(&self) -> usize {
        match self {
            Self::Uart0(_) => 0,
            Self::Uart1(_) => 1,
            Self::Uart2(_) => 2,
            Self::Uart3(_) => 3,
        }
    }
}
impl Platform {
    /// Register an unused controller. A duplicate returns the unchanged token.
    pub fn add_uart(&mut self, instance: UartInstance) -> Result<(), UartInstance> {
        let index = instance.index();
        if self.uarts[index].is_some() {
            return Err(instance);
        }
        self.uarts[index] = Some(instance);
        Ok(())
    }
    pub(crate) fn open_uart(
        &mut self,
        index: u32,
        tx: u32,
        rx: u32,
        baud: u32,
    ) -> Result<Console, u32> {
        let slot = self
            .uarts
            .get_mut(index as usize)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        let instance = slot.take().ok_or(WEIRD_BUSY)?;
        let pin = |id: u32| {
            let bank = match id / 32 {
                0 => gpio::Port::A,
                1 => gpio::Port::B,
                2 => gpio::Port::C,
                3 => gpio::Port::D,
                4 => gpio::Port::E,
                _ => return None,
            };
            Some((bank, (id % 32) as u8))
        };
        let Some(pair) = pin(tx).zip(pin(rx)) else {
            *slot = Some(instance);
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        let Some([tx, rx]) = self.pins.take_many([pair.0, pair.1]) else {
            *slot = Some(instance);
            return Err(WEIRD_BUSY);
        };
        macro_rules! open {
            ($instance:expr, $variant:ident) => {
                uart::Uart::try_new($instance, tx, rx, baud)
                    .map(Console::$variant)
                    .map_err(|(_, token, tx, rx)| {
                        *slot = Some(UartInstance::$variant(token));
                        self.pins.release(tx);
                        self.pins.release(rx);
                        WEIRD_INVALID_ARGUMENT
                    })
            };
        }
        match instance {
            UartInstance::Uart0(i) => open!(i, Uart0),
            UartInstance::Uart1(i) => open!(i, Uart1),
            UartInstance::Uart2(i) => open!(i, Uart2),
            UartInstance::Uart3(i) => open!(i, Uart3),
        }
    }
    pub(crate) fn release_uart(&mut self, uart: Console) {
        macro_rules! release {
            ($uart:expr, $n:literal, $variant:ident) => {{
                let (instance, tx, rx) = $uart.free();
                self.pins.release(tx);
                self.pins.release(rx);
                self.uarts[$n] = Some(UartInstance::$variant(instance));
            }};
        }
        match uart {
            Console::Uart0(u) => release!(u, 0, Uart0),
            Console::Uart1(u) => release!(u, 1, Uart1),
            Console::Uart2(u) => release!(u, 2, Uart2),
            Console::Uart3(u) => release!(u, 3, Uart3),
        }
    }
}
