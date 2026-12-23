//! USB-PD sink transport for the `usbpd` policy engine.
//!
//! Wraps upstream ch32-hal's async PD PHY on PC14/PC15 as a
//! [`usbpd_traits::Driver`]. The application owns the policy: the device
//! policy manager decides what to request and must never ask for more than the
//! board tolerates on VBUS (`board::USB_PD_MAX_MV`). After a hard reset or
//! detach the source returns to 5 V, so a contract voltage stops being valid.
//! Bind `USBPD => InterruptHandler<peripherals::USBPD>` with `bind_interrupts!`.
//!
//! Upstream's PHY reset busy-waits with `ch32_hal::delay::Delay`, which
//! reprograms and stops SysTick, so weird-hal's `usbpd` feature selects the
//! TIM2 time driver.
pub use ch32_hal::usbpd::{Error, InterruptHandler, Sop, UsbPdPhy};
use ch32_hal::{Peri, interrupt::typelevel::Binding, mode::Async, peripherals};
use embassy_time::Timer;
use usbpd_traits::{DriverRxError, DriverTxError};

/// Interval between CC attach checks while no source is connected.
pub const ATTACH_POLL_MS: u64 = 20;

/// PD sink transport over the X035 PHY.
pub struct Driver {
    phy: UsbPdPhy<'static, peripherals::USBPD, Async>,
}

impl Driver {
    /// Start the PHY on the CC pins. CH32X035 has no internal Rd; the board
    /// must fit 5.1 kOhm pull-downs on CC1/CC2.
    pub fn new(
        usbpd: Peri<'static, peripherals::USBPD>,
        cc1: Peri<'static, peripherals::PC14>,
        cc2: Peri<'static, peripherals::PC15>,
        irq: impl Binding<
            <peripherals::USBPD as ch32_hal::usbpd::Instance>::Interrupt,
            InterruptHandler<peripherals::USBPD>,
        > + 'static,
    ) -> Self {
        Self {
            phy: UsbPdPhy::new_async(usbpd, cc1, cc2, irq),
        }
    }

    /// Wait until a source drives CC, then select that line and reset the PHY.
    pub async fn wait_attached(&mut self) {
        while self.phy.reset().is_err() {
            Timer::after_millis(ATTACH_POLL_MS).await;
        }
    }

    /// The underlying PHY, for sniffing or diagnostics.
    pub fn phy(&mut self) -> &mut UsbPdPhy<'static, peripherals::USBPD, Async> {
        &mut self.phy
    }
}

/// Lets a policy engine borrow the transport, so a new engine can be started
/// on the same PHY after the previous one exits.
impl usbpd_traits::Driver for &mut Driver {
    async fn wait_for_vbus(&mut self) {
        (**self).wait_for_vbus().await
    }
    async fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, DriverRxError> {
        (**self).receive(buffer).await
    }
    async fn transmit(&mut self, data: &[u8]) -> Result<(), DriverTxError> {
        (**self).transmit(data).await
    }
    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        (**self).transmit_hard_reset().await
    }
}

impl usbpd_traits::Driver for Driver {
    async fn wait_for_vbus(&mut self) {
        // A bus-powered sink runs only while VBUS is present; CC attach marks
        // a source that can negotiate.
        self.wait_attached().await
    }

    async fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, DriverRxError> {
        match self.phy.receive(buffer).await {
            Ok((Sop::Sop, size)) => Ok(size),
            Ok(_) => Err(DriverRxError::Discarded),
            Err(Error::HardReset) => Err(DriverRxError::HardReset),
            Err(_) => Err(DriverRxError::Discarded),
        }
    }

    async fn transmit(&mut self, data: &[u8]) -> Result<(), DriverTxError> {
        self.phy.transmit(data).await.map_err(|e| match e {
            Error::HardReset => DriverTxError::HardReset,
            _ => DriverTxError::Discarded,
        })
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        self.phy.transmit_hardreset().await.map_err(|e| match e {
            Error::HardReset => DriverTxError::HardReset,
            _ => DriverTxError::Discarded,
        })
    }
}
