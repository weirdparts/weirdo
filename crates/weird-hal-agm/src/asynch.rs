//! Cooperative adapters. Sample the hardware once per millisecond without
//! replacing the USB recovery handler or retaining caller buffers across IRQs.
use crate::{fabric::Gpio, usb::UsbSerial};
use embassy_time::Timer;
use embedded_io_async::{ErrorType, Read, Write};

impl Gpio {
    /// Wait for all selected pin levels to match. Pulses shorter than the
    /// sampling interval can be missed. Use watch() for edge capture.
    pub async fn wait_for_level(&self, mask: u8, levels: u8) {
        while (self.read() ^ levels) & mask != 0 {
            Timer::after_millis(1).await;
        }
    }
}

impl ErrorType for UsbSerial {
    type Error = core::convert::Infallible;
}

impl Read for UsbSerial {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        loop {
            let n = self.read(buf);
            if n != 0 || buf.is_empty() {
                return Ok(n);
            }
            Timer::after_millis(1).await;
        }
    }
}

impl Write for UsbSerial {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        loop {
            let n = self.write(buf);
            if n != 0 || buf.is_empty() {
                return Ok(n);
            }
            Timer::after_millis(1).await;
        }
    }
    async fn flush(&mut self) -> Result<(), Self::Error> {
        while !self.tx_idle() {
            Timer::after_millis(1).await;
        }
        Ok(())
    }
}
