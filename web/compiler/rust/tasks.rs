// Futures live in static storage sized by the application compiler. The board
// SDK polls them from real Embassy TaskStorage and owns the timer queue.
use core::{
    cell::UnsafeCell,
    future::Future,
    pin::Pin,
    task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
};

type Callback = unsafe extern "C" fn(*mut u8, usize) -> bool;
unsafe extern "C" {
    fn browser_spawn(poll: Callback, data: *mut u8) -> bool;
    fn browser_wake(id: usize);
    fn browser_deadline(ms: u64) -> u64;
    fn browser_timer(ticks: u64, id: usize) -> bool;
}

fn raw(id: *const ()) -> RawWaker {
    unsafe fn wake(id: *const ()) {
        unsafe { browser_wake(id as usize) }
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(raw, wake, wake, |_| {});
    RawWaker::new(id, &VTABLE)
}

pub mod time {
    use super::*;
    pub struct Timer(u64);
    impl Timer {
        pub fn after_millis(ms: u64) -> Self {
            Self(unsafe { browser_deadline(ms) })
        }
    }
    impl Future for Timer {
        type Output = ();
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if unsafe { browser_timer(self.0, cx.waker().data() as usize) } {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Spawner(());
pub struct Token(Callback, *mut u8);
impl Spawner {
    pub fn spawn(&self, token: Token) {
        assert!(
            unsafe { browser_spawn(token.0, token.1) },
            "Browser task limit reached"
        );
    }
}
#[doc(hidden)]
pub fn start() -> Spawner {
    Spawner(())
}

#[repr(C, align(16))]
pub struct Slot<const N: usize> {
    data: UnsafeCell<[core::mem::MaybeUninit<u8>; N]>,
    busy: UnsafeCell<bool>,
}
// Only the single foreground executor can call reserve() and poll().
unsafe impl<const N: usize> Sync for Slot<N> {}
impl<const N: usize> Slot<N> {
    pub const fn new() -> Self {
        Self {
            data: UnsafeCell::new([core::mem::MaybeUninit::uninit(); N]),
            busy: UnsafeCell::new(false),
        }
    }
    pub fn reserve<F: Future + 'static>(&'static self, future: F) -> Result<Token, ()> {
        const {
            assert!(core::mem::size_of::<F>() <= N && core::mem::align_of::<F>() <= 16);
        }
        unsafe {
            if *self.busy.get() {
                return Err(());
            }
            *self.busy.get() = true;
            self.data.get().cast::<F>().write(future);
            Ok(Token(
                Self::poll::<F>,
                (self as *const Self).cast_mut().cast(),
            ))
        }
    }
    unsafe extern "C" fn poll<F: Future>(ptr: *mut u8, id: usize) -> bool {
        let slot = unsafe { &*ptr.cast::<Self>() };
        let future = slot.data.get().cast::<F>();
        let waker = unsafe { Waker::from_raw(raw(id as *const ())) };
        let pinned = unsafe { Pin::new_unchecked(&mut *future) };
        if pinned.poll(&mut Context::from_waker(&waker)).is_pending() {
            return false;
        }
        unsafe {
            future.drop_in_place();
            *slot.busy.get() = false;
        }
        true
    }
}
