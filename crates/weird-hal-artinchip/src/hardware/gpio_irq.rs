//! Non-nesting GPIO interrupts, dispatched by the shared D121 runtime.
use super::{gpio::PinId, mmio};
use core::cell::Cell;
type Handler = fn(PinId);
static HANDLERS: [critical_section::Mutex<Cell<Option<Handler>>>; 160] =
    [const { critical_section::Mutex::new(Cell::new(None)) }; 160];
/// GPIO edge or level detection.
#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub enum Trigger {
    /// High to low.
    Falling = 0,
    /// Low to high.
    Rising = 1,
    /// Low level. Handler must remove the source before returning.
    Low = 2,
    /// High level. Handler must remove the source before returning.
    High = 3,
    /// Either edge.
    Change = 4,
}
fn index(id: PinId) -> usize {
    id.bank() * 32 + id.number() as usize
}
pub(super) fn listen(id: PinId, trigger: Trigger, handler: Handler) {
    critical_section::with(|cs| {
        let bank = mmio::GPIO + id.bank() * 0x100;
        let config = bank + 0x80 + id.number() as usize * 4;
        mmio::write(bank + 8, mmio::read(bank + 8) & !(1 << id.number()));
        HANDLERS[index(id)].borrow(cs).set(Some(handler));
        mmio::write(
            config,
            (mmio::read(config) & !(7 << 12)) | ((trigger as u32) << 12),
        );
        mmio::write(bank + 0xc, 1 << id.number());
        mmio::write(bank + 8, mmio::read(bank + 8) | (1 << id.number()));
        mmio::enable_irq(68 + id.bank());
    });
}
pub(super) fn unlisten(id: PinId) {
    critical_section::with(|cs| {
        let bank = mmio::GPIO + id.bank() * 0x100;
        mmio::write(bank + 8, mmio::read(bank + 8) & !(1 << id.number()));
        mmio::write(bank + 0xc, 1 << id.number());
        HANDLERS[index(id)].borrow(cs).set(None);
    });
}
pub(super) fn on_interrupt(bank: usize) {
    let base = mmio::GPIO + bank * 0x100;
    let pending = mmio::read(base + 0xc) & mmio::read(base + 8);
    // Acknowledge this snapshot before callbacks; later edges remain pending.
    mmio::write(base + 0xc, pending);
    mmio::fence();
    let port = [
        super::gpio::Port::A,
        super::gpio::Port::B,
        super::gpio::Port::C,
        super::gpio::Port::D,
        super::gpio::Port::E,
    ][bank];
    for bit in 0..32 {
        if pending & (1 << bit) == 0 {
            continue;
        }
        if let Some(id) = PinId::new(port, bit) {
            let handler = critical_section::with(|cs| HANDLERS[index(id)].borrow(cs).get());
            if let Some(handler) = handler {
                handler(id);
            }
        }
    }
}
