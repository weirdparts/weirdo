//! C callbacks of the open I2C target, outside the foreground borrow. The
//! interrupt copies them out before calling, so a callback may close the
//! target or reopen another.
use core::cell::Cell;
use critical_section::Mutex;

pub(crate) type Receive = unsafe extern "C" fn(usize, *const u8, u32);
pub(crate) type Request = unsafe extern "C" fn(usize, *mut u8, u32) -> u32;

#[derive(Clone, Copy)]
pub(crate) struct Callbacks {
    pub receive: Option<Receive>,
    pub request: Option<Request>,
    pub context: usize,
}

static CALLBACKS: Mutex<Cell<Option<Callbacks>>> = Mutex::new(Cell::new(None));

pub(crate) fn set(callbacks: Option<Callbacks>) {
    critical_section::with(|cs| CALLBACKS.borrow(cs).set(callbacks));
}

fn get() -> Option<Callbacks> {
    critical_section::with(|cs| CALLBACKS.borrow(cs).get())
}

/// Bytes the controller wrote; valid only during the callback.
pub(crate) fn receive(bytes: &[u8]) {
    if let Some(Callbacks {
        receive: Some(receive),
        context,
        ..
    }) = get()
    {
        // SAFETY: registration requires a valid callback and context until
        // close; the slice outlives the call.
        unsafe { receive(context, bytes.as_ptr(), bytes.len() as u32) }
    }
}

/// Fill a reply; lengths above the buffer are clamped.
pub(crate) fn request(reply: &mut [u8]) -> usize {
    match get() {
        Some(Callbacks {
            request: Some(request),
            context,
            ..
        }) => {
            // SAFETY: as above; `reply` is writable for its length.
            let n = unsafe { request(context, reply.as_mut_ptr(), reply.len() as u32) };
            (n as usize).min(reply.len())
        }
        _ => 0,
    }
}
