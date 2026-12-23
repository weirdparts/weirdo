//! Static ISR callback slots, separate from the foreground platform borrow.
use core::cell::Cell;
#[derive(Clone, Copy)]
pub(crate) struct Callback {
    pub function: unsafe extern "C" fn(usize),
    pub context: usize,
}
static CALLBACKS: [critical_section::Mutex<Cell<Option<Callback>>>; crate::backend::IRQ_SLOTS] =
    [const { critical_section::Mutex::new(Cell::new(None)) }; crate::backend::IRQ_SLOTS];
pub(crate) fn set(id: usize, callback: Option<Callback>) {
    critical_section::with(|cs| CALLBACKS[id].borrow(cs).set(callback));
}
pub(crate) fn dispatch(id: usize) {
    let callback = critical_section::with(|cs| CALLBACKS[id].borrow(cs).get());
    if let Some(callback) = callback {
        // SAFETY: registration requires a valid ISR function/context until detach.
        // Dispatch and detach are serialized on the sole, non-nesting hart.
        unsafe {
            (callback.function)(callback.context);
        }
    }
}
