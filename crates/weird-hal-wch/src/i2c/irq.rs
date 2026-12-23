//! I2C1 event and error interrupts: the async master and target mode. This
//! module defines the I2C1_EV and I2C1_ER handlers; do not also bind them
//! with upstream's async I2C driver.
use super::engine::{End, Handler, Regs, Status, Target as Engine};
use super::hardware::{Refused, attach, clock, finish_frame, pad, power_on};
use super::{Error, route, target_address, timing};
use crate::pac;
use ch32_hal::{
    Peri,
    gpio::AnyPin,
    interrupt::typelevel::{I2C1_ER, I2C1_EV, Interrupt},
    peripherals,
};
use core::cell::{Cell, RefCell};
use critical_section::Mutex;

/// The active mode's interrupt service; `None` masks the controller's events.
type Service = Option<fn()>;
static DISPATCH: Mutex<Cell<Service>> = Mutex::new(Cell::new(None));

fn install(service: Service) {
    critical_section::with(|cs| DISPATCH.borrow(cs).set(service));
    if service.is_some() {
        I2C1_EV::unpend();
        I2C1_ER::unpend();
        // The service and its state are installed before the unmask.
        unsafe {
            I2C1_EV::enable();
            I2C1_ER::enable();
        }
    } else {
        I2C1_EV::disable();
        I2C1_ER::disable();
    }
}

fn mask_events() {
    pac::I2C1.ctlr2().modify(|w| {
        w.set_itevten(false);
        w.set_itbufen(false);
        w.set_iterren(false);
    });
}

fn dispatch() {
    match critical_section::with(|cs| DISPATCH.borrow(cs).get()) {
        Some(service) => service(),
        None => mask_events(),
    }
}
#[ch32_hal::interrupt]
fn I2C1_EV() {
    dispatch()
}
#[ch32_hal::interrupt]
fn I2C1_ER() {
    dispatch()
}

/// Read STAR1 and clear its error flags, which are write-zero.
fn snapshot() -> Status {
    let r = pac::I2C1;
    let s = r.star1().read();
    if s.af() || s.arlo() || s.ovr() || s.berr() {
        r.star1().modify(|w| {
            w.set_af(false);
            w.set_arlo(false);
            w.set_ovr(false);
            w.set_berr(false);
        });
    }
    Status::from_bits(s.0)
}

struct Hw;
impl Regs for Hw {
    fn write_data(&mut self, byte: u8) {
        pac::I2C1.datar().write(|w| w.set_datar(byte));
    }
    fn read_data(&mut self) -> u8 {
        pac::I2C1.datar().read().datar()
    }
    fn clear_addr(&mut self) -> bool {
        pac::I2C1.star2().read().tra()
    }
    fn start(&mut self, ack: bool) {
        pac::I2C1.ctlr1().modify(|w| {
            w.set_start(true);
            w.set_ack(ack);
        });
    }
    fn set_ack(&mut self, ack: bool) {
        pac::I2C1.ctlr1().modify(|w| w.set_ack(ack));
    }
    fn stop(&mut self) {
        pac::I2C1.ctlr1().modify(|w| w.set_stop(true));
    }
    fn end_frame(&mut self, ending: End) {
        finish_frame(ending);
    }
    fn master(&mut self) -> bool {
        pac::I2C1.star2().read().msl()
    }
    fn buffer_events(&mut self, on: bool) {
        pac::I2C1.ctlr2().modify(|w| w.set_itbufen(on));
    }
    fn release(&mut self) {
        pac::I2C1.ctlr1().modify(|w| w.set_ack(true));
    }
}

#[cfg(feature = "embassy")]
mod master {
    use super::super::engine::{Master, Progress, len};
    use super::super::hardware::{I2c, abort, ready};
    use super::{Error, Hw, install, mask_events, snapshot};
    use crate::pac;
    use core::{
        cell::RefCell,
        future::{Future, poll_fn},
        pin::Pin,
        task::Poll,
    };
    use critical_section::Mutex;
    use embassy_sync::waitqueue::AtomicWaker;
    use embassy_time::{Duration, Timer};
    use embedded_hal::i2c::{Operation, SevenBitAddress};

    /// The same budget as one blocking phase: an event must follow within it.
    const PHASE: Duration = Duration::from_millis(25);

    struct Ops(*mut [Operation<'static>]);
    // The future that owns the operations is suspended while the interrupt
    // uses them, and clears the job before it returns or is dropped.
    unsafe impl Send for Ops {}

    struct Job {
        engine: Master,
        ops: Ops,
        result: Option<Result<(), Error>>,
        events: u32,
    }
    static JOB: Mutex<RefCell<Option<Job>>> = Mutex::new(RefCell::new(None));
    static WAKER: AtomicWaker = AtomicWaker::new();

    fn service() {
        let done = critical_section::with(|cs| {
            let mut job = JOB.borrow_ref_mut(cs);
            let Some(job) = job.as_mut().filter(|j| j.result.is_none()) else {
                mask_events();
                return false;
            };
            let status = snapshot();
            // SAFETY: see `Ops`; no other reference exists while pending.
            let ops = unsafe { &mut *job.ops.0 };
            job.events = job.events.wrapping_add(1);
            match job.engine.event(&mut Hw, ops, status) {
                Progress::Pending => false,
                Progress::Done(result) => {
                    job.result = Some(result);
                    mask_events();
                    true
                }
            }
        });
        if done {
            WAKER.wake();
        }
    }

    /// Clears the job if the future is dropped mid-segment and resets the bus.
    struct Cancel {
        armed: bool,
        hz: u32,
        pads: (u8, u8),
    }
    impl Drop for Cancel {
        fn drop(&mut self) {
            critical_section::with(|cs| {
                mask_events();
                JOB.borrow_ref_mut(cs).take();
            });
            install(None);
            if self.armed {
                abort(self.hz, self.pads.0, self.pads.1);
            }
        }
    }

    impl I2c {
        /// [`I2c::segment`] driven by the I2C1 interrupts. The same frames,
        /// held-bus and error recovery apply; each bus event must follow the
        /// previous one within about 25 ms. A dropped future releases the bus.
        pub async fn segment_async(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
            stop: bool,
        ) -> Result<(), Error> {
            if address > 0x7f || operations.iter().all(|op| len(op) == 0) {
                self.cancel();
                return Err(Error::InvalidArgument);
            }
            let result = self.run_async(address, operations, stop).await;
            self.finish(result, stop)
        }

        async fn run_async(
            &mut self,
            address: u8,
            ops: &mut [Operation<'_>],
            end: bool,
        ) -> Result<(), Error> {
            let (held, armed) = (self.held, self.armed);
            // Cancellation leaves a reset bus, so assume that until done.
            self.held = false;
            self.armed = false;
            if !held {
                ready()?;
            }
            let mut cancel = Cancel {
                armed: true,
                hz: self.hz,
                pads: self.pads(),
            };
            let ops = ops as *mut [Operation<'_>];
            let begun = critical_section::with(|cs| {
                let mut engine = Master::new(address, end, held, armed);
                pac::I2C1.ctlr2().modify(|w| {
                    w.set_itevten(true);
                    w.set_iterren(true);
                });
                // SAFETY: `ops` is exclusively borrowed for this call.
                let progress = engine.begin(&mut Hw, unsafe { &mut *ops });
                *JOB.borrow_ref_mut(cs) = Some(Job {
                    engine,
                    // Lifetime erased: see `Ops`.
                    ops: Ops(unsafe {
                        core::mem::transmute::<*mut [Operation<'_>], *mut [Operation<'static>]>(ops)
                    }),
                    result: None,
                    events: 0,
                });
                progress
            });
            install(Some(service));
            if let Progress::Done(result) = begun {
                cancel.armed = false;
                return result;
            }
            let mut timer = Timer::after(PHASE);
            let mut seen = 0;
            let result = poll_fn(|cx| {
                WAKER.register(cx.waker());
                let (result, events) = critical_section::with(|cs| {
                    let job = JOB.borrow_ref(cs);
                    let job = job.as_ref().unwrap();
                    (job.result, job.events)
                });
                if let Some(result) = result {
                    return Poll::Ready(result);
                }
                if Pin::new(&mut timer).poll(cx).is_ready() {
                    if events == seen {
                        return Poll::Ready(Err(Error::Timeout));
                    }
                    seen = events;
                    timer = Timer::after(PHASE);
                    let _ = Pin::new(&mut timer).poll(cx);
                }
                Poll::Pending
            })
            .await;
            let job = critical_section::with(|cs| {
                mask_events();
                JOB.borrow_ref_mut(cs).take().unwrap()
            });
            // `finish` performs the error recovery.
            cancel.armed = false;
            drop(cancel);
            if result.is_ok() {
                self.armed = job.engine.armed();
            }
            result
        }
    }

    impl embedded_hal_async::i2c::I2c<SevenBitAddress> for I2c {
        async fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Error> {
            if operations.iter().all(|op| len(op) == 0) {
                // An address-only probe is a few bit times; it stays blocking.
                return self.probe(address);
            }
            self.segment_async(address, operations, true).await
        }
    }
}

struct Active {
    engine: Engine,
    handler: Handler,
}
static TARGET: Mutex<RefCell<Option<Active>>> = Mutex::new(RefCell::new(None));
/// Bumped by every open and close, so a handler may close (or reopen) the
/// target without the interrupt restoring stale state afterwards.
static OPENED: Mutex<Cell<u32>> = Mutex::new(Cell::new(0));

fn target_service() {
    critical_section::with(|cs| {
        let opened = OPENED.borrow(cs).get();
        // Taken out while the handler runs, so it can call `Target::free`.
        let Some(mut active) = TARGET.borrow_ref_mut(cs).take() else {
            mask_events();
            return;
        };
        let status = snapshot();
        let handler = active.handler;
        active.engine.event(&mut Hw, status, &handler);
        if OPENED.borrow(cs).get() == opened {
            *TARGET.borrow_ref_mut(cs) = Some(active);
        }
    });
}

/// I2C1 as a seven-bit target (slave) on a run-time route. Received writes
/// and read requests reach a [`Handler`] from the interrupt; SCL is
/// stretched while a request is prepared. General call is not answered.
pub struct Target {
    i2c: Peri<'static, peripherals::I2C1>,
    scl: Peri<'static, AnyPin>,
    sda: Peri<'static, AnyPin>,
    address: u8,
}

impl Target {
    /// Answer `address` (0x08..=0x77) on the route's pads. External pull-ups
    /// are required. Ownership returns on refusal.
    #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
    pub fn new(
        i2c: Peri<'static, peripherals::I2C1>,
        scl: Peri<'static, AnyPin>,
        sda: Peri<'static, AnyPin>,
        address: u8,
        handler: Handler,
    ) -> Result<Self, Refused> {
        let Some(remap) = route(pad(&scl), pad(&sda)) else {
            return Err((Error::Route, i2c, scl, sda));
        };
        if !target_address(address) {
            return Err((Error::InvalidArgument, i2c, scl, sda));
        }
        power_on(remap);
        attach(pad(&scl), pad(&sda));
        let r = pac::I2C1;
        let clock = clock();
        let (ccr, fast) = timing(clock, 100_000).unwrap();
        r.ctlr1().write(|w| w.set_swrst(true));
        r.ctlr1().write(|w| w.set_swrst(false));
        r.ckcfgr().write(|w| {
            w.set_f_s(fast);
            w.set_ccr(ccr);
        });
        critical_section::with(|cs| {
            let opened = OPENED.borrow(cs);
            opened.set(opened.get().wrapping_add(1));
            *TARGET.borrow_ref_mut(cs) = Some(Active {
                engine: Engine::new(),
                handler,
            });
        });
        r.ctlr2().write(|w| {
            w.set_freq((clock / 1_000_000) as u8);
            w.set_itevten(true);
            w.set_iterren(true);
        });
        // ACK can only be set once the controller is enabled; the address
        // follows, in WCH's I2C_Init order. Bit 14 ("must be 1" on the parts
        // this IP comes from) reads back as 0 on the X035 and is set anyway.
        r.ctlr1().write(|w| w.set_pe(true));
        r.ctlr1().modify(|w| w.set_ack(true));
        r.oaddr1().write(|w| {
            w.set_add7_1(address);
            w.set_must1(true);
        });
        install(Some(target_service));
        Ok(Self {
            i2c,
            scl,
            sda,
            address,
        })
    }

    /// The answered address.
    pub fn address(&self) -> u8 {
        self.address
    }

    /// Stop answering and return the owners. A handler may call this; the
    /// interrupt then finishes without touching the closed target.
    pub fn free(
        self,
    ) -> (
        Peri<'static, peripherals::I2C1>,
        Peri<'static, AnyPin>,
        Peri<'static, AnyPin>,
    ) {
        install(None);
        mask_events();
        pac::I2C1.ctlr1().write(|w| w.set_pe(false));
        critical_section::with(|cs| {
            let opened = OPENED.borrow(cs);
            opened.set(opened.get().wrapping_add(1));
            TARGET.borrow_ref_mut(cs).take();
        });
        pac::RCC.apb1pcenr().modify(|w| w.set_i2c1en(false));
        (self.i2c, self.scl, self.sda)
    }
}
