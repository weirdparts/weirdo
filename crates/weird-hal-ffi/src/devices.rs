//! Board-installed devices retain their hardware ownership between foreign opens.
use crate::{WEIRD_BUSY, WEIRD_NOT_SUPPORTED};

const CAPACITY: usize = 4;
struct Device<T> {
    value: T,
    claimed: bool,
}
pub(crate) struct Devices<T> {
    slots: [Option<Device<T>>; CAPACITY],
    len: usize,
}
impl<T> Devices<T> {
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; CAPACITY],
            len: 0,
        }
    }
    pub fn add(&mut self, value: T) -> Result<u32, T> {
        if self.len == CAPACITY {
            return Err(value);
        }
        let index = self.len;
        self.slots[index] = Some(Device {
            value,
            claimed: false,
        });
        self.len += 1;
        Ok(index as u32)
    }
    pub fn count(&self) -> u32 {
        self.len as u32
    }
    pub fn claim(&mut self, index: u32) -> Result<(), u32> {
        let device = self
            .slots
            .get_mut(index as usize)
            .and_then(Option::as_mut)
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        if device.claimed {
            return Err(WEIRD_BUSY);
        }
        device.claimed = true;
        Ok(())
    }
    // Only generation-checked handles can reach these methods.
    pub fn get(&mut self, index: u32) -> &mut T {
        &mut self.slots[index as usize].as_mut().unwrap().value
    }
    pub fn release(&mut self, index: u32) {
        self.slots[index as usize].as_mut().unwrap().claimed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_registration_and_independent_claims() {
        let mut devices = Devices::new();
        for value in 0..4 {
            assert_eq!(devices.add(value + 10), Ok(value));
        }
        assert_eq!(devices.add(99), Err(99));
        assert_eq!(devices.count(), 4);
        assert_eq!(devices.claim(4), Err(WEIRD_NOT_SUPPORTED));
        devices.claim(0).unwrap();
        devices.claim(1).unwrap();
        assert_eq!(devices.claim(0), Err(WEIRD_BUSY));
        *devices.get(0) = 42;
        assert_eq!(*devices.get(1), 11);
        devices.release(0);
        devices.claim(0).unwrap();
        assert_eq!(*devices.get(0), 42);
    }
}
