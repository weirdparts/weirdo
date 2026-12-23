//! One bounded namespace prevents cross-kind handle confusion.
use crate::{WEIRD_CAPACITY, WEIRD_INVALID_HANDLE};
// The CH32 Arduino core keeps one handle per pin it uses; 42 LQFP48 GPIO plus
// console, watchdog, storage, UART, I2C and SPI need more than D121's 16.
#[cfg(all(target_arch = "riscv32", target_os = "none", feature = "x035"))]
const SLOTS: usize = 48;
#[cfg(not(all(target_arch = "riscv32", target_os = "none", feature = "x035")))]
const SLOTS: usize = 16;
const LAST_GENERATION: u32 = 0x00ff_ffff;

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}
pub(crate) struct Handles<T> {
    slots: [Slot<T>; SLOTS],
}
impl<T> Handles<T> {
    pub const fn new() -> Self {
        Self {
            slots: [const {
                Slot {
                    generation: 1,
                    value: None,
                }
            }; SLOTS],
        }
    }
    // Reserve storage before acquiring a peripheral. Exhaustion cannot consume it.
    pub fn vacant(&self) -> Result<u32, u32> {
        self.slots
            .iter()
            .enumerate()
            .find(|(_, s)| s.value.is_none() && s.generation != 0)
            .map(|(i, s)| (s.generation << 8) | (i as u32 + 1))
            .ok_or(WEIRD_CAPACITY)
    }
    pub fn insert(&mut self, handle: u32, value: T) {
        let slot = &mut self.slots[(handle & 255) as usize - 1];
        debug_assert!(slot.value.is_none() && slot.generation == handle >> 8);
        slot.value = Some(value);
    }
    fn slot(&mut self, handle: u32) -> Result<&mut Slot<T>, u32> {
        let index = (handle & 255).checked_sub(1).ok_or(WEIRD_INVALID_HANDLE)? as usize;
        let slot = self.slots.get_mut(index).ok_or(WEIRD_INVALID_HANDLE)?;
        if slot.generation == 0 || slot.generation != handle >> 8 || slot.value.is_none() {
            return Err(WEIRD_INVALID_HANDLE);
        }
        Ok(slot)
    }
    pub fn get(&mut self, handle: u32) -> Result<&mut T, u32> {
        Ok(self.slot(handle)?.value.as_mut().unwrap())
    }
    pub fn remove(&mut self, handle: u32) -> Result<T, u32> {
        let slot = self.slot(handle)?;
        let value = slot.value.take().unwrap();
        // Retire on exhaustion. Wrapping would resurrect a stale foreign handle.
        slot.generation = if slot.generation == LAST_GENERATION {
            0
        } else {
            slot.generation + 1
        };
        Ok(value)
    }
    pub fn first(&self) -> Option<u32> {
        self.slots
            .iter()
            .enumerate()
            .find(|(_, s)| s.value.is_some())
            .map(|(i, s)| (s.generation << 8) | (i as u32 + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_unknown_full_and_exhausted_slots() {
        let mut table = Handles::new();
        let first = table.vacant().unwrap();
        table.insert(first, 7);
        assert_eq!(table.remove(first), Ok(7));
        assert_eq!(table.get(first), Err(WEIRD_INVALID_HANDLE));
        for invalid in [0, 1, 256, 273, u32::MAX] {
            assert_eq!(table.get(invalid), Err(WEIRD_INVALID_HANDLE));
        }
        table.slots[0].generation = LAST_GENERATION;
        let last = table.vacant().unwrap();
        table.insert(last, 8);
        assert_eq!(table.remove(last), Ok(8));
        assert_eq!(table.slots[0].generation, 0);
        for _ in 1..SLOTS {
            let h = table.vacant().unwrap();
            table.insert(h, 9);
        }
        assert_eq!(table.vacant(), Err(WEIRD_CAPACITY));
        while let Some(h) = table.first() {
            table.remove(h).unwrap();
        }
        assert_eq!(table.get(last), Err(WEIRD_INVALID_HANDLE));
        assert_eq!(table.get(first), Err(WEIRD_INVALID_HANDLE));
    }
}
