//! The configured runtime console retains its UART and pad owners.
use crate::*;
use weird_hal::chip::uart;

/// The board's configured console. The instance and both pads remain owned.
pub enum Console {
    /// UART0.
    Uart0(uart::Uart<0>),
    /// UART1.
    Uart1(uart::Uart<1>),
    /// UART2.
    Uart2(uart::Uart<2>),
    /// UART3.
    Uart3(uart::Uart<3>),
}
macro_rules! console_from {
    ($n:literal, $variant:ident) => {
        impl From<uart::Uart<$n>> for Console {
            fn from(value: uart::Uart<$n>) -> Self {
                Self::$variant(value)
            }
        }
    };
}
console_from!(0, Uart0);
console_from!(1, Uart1);
console_from!(2, Uart2);
console_from!(3, Uart3);
macro_rules! console_call {
    ($this:expr, $method:ident $(, $arg:expr)*) => {
        match $this {
            Console::Uart0(u) => u.$method($($arg),*),
            Console::Uart1(u) => u.$method($($arg),*),
            Console::Uart2(u) => u.$method($($arg),*),
            Console::Uart3(u) => u.$method($($arg),*),
        }
    };
}
impl Console {
    pub(crate) fn read(&mut self) -> Result<Option<u8>, u32> {
        console_call!(self, try_read).map_err(|_| WEIRD_IO)
    }
    pub(crate) fn write(&mut self, byte: u8) -> bool {
        console_call!(self, try_write, byte)
    }
    pub(crate) fn idle(&self) -> bool {
        console_call!(self, is_tx_idle)
    }
}
