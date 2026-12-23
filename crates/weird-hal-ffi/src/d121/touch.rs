//! Touch input over an owned I2C bus and control pads.
use crate::*;
use weird_hal::chip::i2c::I2c;

/// An initialized touch bus, consumed from board setup.
pub enum TouchBus {
    /// First I2C controller.
    I2c0(I2c<0>),
    /// Second I2C controller.
    I2c1(I2c<1>),
}
impl From<I2c<0>> for TouchBus {
    fn from(bus: I2c<0>) -> Self {
        Self::I2c0(bus)
    }
}
impl From<I2c<1>> for TouchBus {
    fn from(bus: I2c<1>) -> Self {
        Self::I2c1(bus)
    }
}

/// An independent GT911 controller with its own bus, bounds and control pads.
pub struct Touch {
    touch: TouchBus,
    address: u8,
    width: u16,
    height: u16,
    _control_pins: [weird_hal::chip::gpio::Input; 2],
}
impl Touch {
    /// Initialize GT911 against the board's coordinate bounds. No display owner
    /// is needed; boards may install touch independently of a display.
    pub fn new(
        mut touch: TouchBus,
        address: u8,
        width: u16,
        height: u16,
        control_pins: [weird_hal::chip::gpio::Input; 2],
    ) -> Result<Self, u32> {
        let result = match &mut touch {
            TouchBus::I2c0(bus) => weird_gt911::initialize(bus, address, width, height),
            TouchBus::I2c1(bus) => weird_gt911::initialize(bus, address, width, height),
        };
        result.map_err(|_| WEIRD_IO)?;
        Ok(Self {
            touch,
            address,
            width,
            height,
            _control_pins: control_pins,
        })
    }
    pub(super) fn touch_poll(&mut self) -> Result<WeirdTouchReport, u32> {
        let contacts = match &mut self.touch {
            TouchBus::I2c0(bus) => weird_gt911::poll(bus, self.address, self.width, self.height),
            TouchBus::I2c1(bus) => weird_gt911::poll(bus, self.address, self.width, self.height),
        }
        .map_err(|_| WEIRD_IO)?
        .ok_or(WEIRD_WOULD_BLOCK)?;
        let mut report = WeirdTouchReport {
            status: WEIRD_OK,
            count: contacts.len() as u32,
            ..Default::default()
        };
        for (out, c) in report.contacts.iter_mut().zip(contacts.iter()) {
            *out = WeirdContact {
                id: u32::from(c.id()),
                x: u32::from(c.x()),
                y: u32::from(c.y()),
            };
        }
        Ok(report)
    }
}
