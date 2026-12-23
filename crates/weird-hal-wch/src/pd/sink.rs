//! Interrupt-driven X035 USB-PD PHY for the [`proto`] sink engine.
//!
//! The USBPD interrupt receives each message, answers GoodCRC about 30 µs
//! after it ends, runs the engine and transmits its reply, polling for the
//! source's GoodCRC with bounded busy-waits (at most a few milliseconds per
//! message). Protocol timers run in the same interrupt when [`service`] finds
//! a deadline has passed; applications call [`Sink::poll`] or [`service`]
//! every few milliseconds. Negotiation itself needs no polling.
use super::proto::{self, Action, Engine, Message, State};
use ch32_hal::{
    Peri,
    interrupt::typelevel::{Interrupt, USBPD},
    pac::{
        self,
        usbpd::vals::{BmcAux, CcSel, PortCcCe},
    },
    peripherals,
};
use core::{
    cell::{Cell, UnsafeCell},
    mem::MaybeUninit,
};
use critical_section::Mutex;
use embassy_time::Instant;
use portable_atomic::{AtomicBool, AtomicU32, Ordering};

pub use proto::{Contract, Pdo, event};

/// Interval between CC attach checks while detached.
const ATTACH_POLL_MS: u32 = 20;
/// Interval between CC detach checks while attached.
const DETACH_POLL_MS: u32 = 250;
/// BMC_CLK_CNT at 48 MHz HCLK: 600 kHz half-bit transmit, receive sampling.
const TX_CLOCK: u16 = 80 - 1;
const RX_CLOCK: u16 = 120 - 1;
/// TX_SEL ordered sets.
const SOP0: u8 = 0;
const HARD_RESET: u8 = 0xa9;

/// DMA buffers. Reception also stores the 4-byte CRC; the receive buffer
/// leaves room beyond the 34-byte maximum for a malformed frame.
#[repr(C, align(4))]
struct Buffer<const N: usize>(UnsafeCell<[u8; N]>);
// SAFETY: the buffers are touched only by the USBPD interrupt and the PHY DMA.
unsafe impl<const N: usize> Sync for Buffer<N> {}
static RX: Buffer<64> = Buffer(UnsafeCell::new([0; 64]));
static TX: Buffer<36> = Buffer(UnsafeCell::new([0; 36]));
fn offset<const N: usize>(buffer: &Buffer<N>) -> u16 {
    // The PHY takes the SRAM address's low half-word.
    buffer.0.get() as usize as u16
}

struct Shared {
    engine: Engine,
    /// Next attach or detach check.
    check_at: u32,
    /// Consecutive detach checks without Rp on the selected CC line.
    misses: u8,
    events: u32,
}
// Uninitialized rather than `Option` so the slot costs no flash initializer.
struct Slot(UnsafeCell<MaybeUninit<Shared>>);
// SAFETY: written once in `Sink::start` before INSTALLED is set and the
// interrupt is enabled; then accessed by the USBPD interrupt, and from thread
// mode only inside critical sections, which mask that interrupt. No other
// interrupt touches it.
unsafe impl Sync for Slot {}
static SINK: Slot = Slot(UnsafeCell::new(MaybeUninit::uninit()));
static INSTALLED: AtomicBool = AtomicBool::new(false);
static STARTED: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
/// Installed by `Sink::start`, so the vector alone links no protocol code.
type Handler = Option<fn()>;
static HANDLER: Mutex<Cell<Handler>> = Mutex::new(Cell::new(None));
static NEXT: AtomicU32 = AtomicU32::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);

const _: () = assert!(
    embassy_time::TICK_HZ == 1_000_000,
    "the USB-PD sink expects the default 1 MHz Embassy tick"
);
/// Milliseconds within 0.05%, without a 64-bit division (about 1 KB on RV32).
fn now_ms() -> u32 {
    (((Instant::now().as_ticks() >> 3) * 131) >> 14) as u32
}
fn now_us() -> u32 {
    Instant::now().as_ticks() as u32
}
fn spin_us(us: u32) {
    let start = now_us();
    while now_us().wrapping_sub(start) < us {}
}
fn regs() -> pac::usbpd::Usbpd {
    pac::USBPD
}
fn port(cc: CcSel) -> pac::common::Reg<pac::usbpd::regs::PortCc, pac::common::RW> {
    regs().port_cc(if cc == CcSel::CC1 { 0 } else { 2 })
}

/// A source Rp is present on `cc` (above the 0.22 V vRd-Connect threshold).
fn sense(cc: CcSel, threshold: PortCcCe) -> bool {
    port(cc).modify(|w| w.set_cc_ce(threshold));
    spin_us(2);
    let present = port(cc).read().pa_cc_ai();
    port(cc).modify(|w| w.set_cc_ce(PortCcCe::V0_66));
    present
}

fn clear_flags() {
    regs().status().write(|w| {
        w.set_if_tx_end(true);
        w.set_if_rx_reset(true);
        w.set_if_rx_act(true);
        w.set_if_rx_byte(true);
        w.set_if_rx_bit(true);
        w.set_buf_err(true);
    });
}

/// Arm the receiver into RX, with completion and Hard Reset interrupts.
fn rx_mode() {
    let r = regs();
    r.config().modify(|w| w.set_pd_all_clr(true));
    r.config().modify(|w| w.set_pd_all_clr(false));
    r.dma().write_value(offset(&RX));
    r.control().modify(|w| w.set_pd_tx_en(false));
    r.bmc_clk_cnt().write(|w| w.set_bmc_clk_cnt(RX_CLOCK));
    r.config().modify(|w| {
        w.set_ie_rx_act(true);
        w.set_ie_rx_reset(true);
        w.set_ie_tx_end(false);
    });
    r.control().modify(|w| w.set_bmc_start(true));
}

/// Transmit one ordered set and payload, then return to RX. False if the
/// PHY did not finish within 2 ms.
fn transmit(sop: u8, bytes: &[u8]) -> bool {
    let r = regs();
    let cc = r.config().read().cc_sel();
    port(cc).modify(|w| w.set_cc_lve(true));
    r.bmc_clk_cnt().write(|w| w.set_bmc_clk_cnt(TX_CLOCK));
    // SAFETY: the receiver is idle; only this interrupt touches the TX buffer.
    let buffer = unsafe { &mut *TX.0.get() };
    buffer[..bytes.len()].copy_from_slice(bytes);
    r.dma()
        .write_value(if bytes.is_empty() { 0 } else { offset(&TX) });
    r.tx_sel().write(|w| w.0 = sop);
    r.bmc_tx_sz().write(|w| w.set_bmc_tx_sz(bytes.len() as u16));
    r.control().modify(|w| w.set_pd_tx_en(true));
    clear_flags();
    r.control().modify(|w| w.set_bmc_start(true));
    let start = now_us();
    let done = loop {
        if r.status().read().if_tx_end() {
            break true;
        }
        if now_us().wrapping_sub(start) > 2000 {
            break false;
        }
    };
    r.status().write(|w| w.set_if_tx_end(true));
    port(cc).modify(|w| w.set_cc_lve(false));
    rx_mode();
    done
}

/// Consume a completed reception and re-arm the receiver.
fn take_rx() -> Option<Message> {
    let r = regs();
    let sop = r.status().read().bmc_aux() == BmcAux::SOP0;
    let len = usize::from(r.bmc_byte_cnt().read().bmc_byte_cnt());
    r.status().write(|w| w.set_if_rx_act(true));
    // SAFETY: the reception completed; the DMA does not write until re-armed.
    let message = (sop && (6..=34).contains(&len))
        .then(|| Message::decode(unsafe { &(&*RX.0.get())[..len - 4] }))
        .flatten();
    rx_mode();
    message
}

enum Sent {
    Acknowledged,
    Lost,
    HardReset,
}
/// Send `message`, retrying until the source's GoodCRC with its MessageID
/// arrives (tReceive about 1 ms per attempt).
fn send(message: &Message, retries: u8) -> Sent {
    let mut wire = [0; 30];
    let len = message.encode(&mut wire);
    for _ in 0..=retries {
        spin_us(30);
        if !transmit(SOP0, &wire[..len]) {
            continue;
        }
        let start = now_us();
        while now_us().wrapping_sub(start) < 1100 {
            let status = regs().status().read();
            if status.if_rx_reset() {
                return Sent::HardReset;
            }
            if status.if_rx_act()
                && let Some(reply) = take_rx()
                && reply.is_control(proto::control::GOOD_CRC)
                && reply.id() == message.id()
            {
                return Sent::Acknowledged;
            }
        }
    }
    Sent::Lost
}

fn run(s: &mut Shared, mut action: Action) {
    loop {
        let now = now_ms();
        match action {
            Action::None => return,
            Action::HardReset => {
                spin_us(30);
                transmit(HARD_RESET, &[]);
                s.engine.hard_reset_sent(now);
                return;
            }
            Action::Send(message) => {
                let retries = if s.engine.revision() >= proto::REV30 {
                    2
                } else {
                    3
                };
                action = match send(&message, retries) {
                    Sent::Acknowledged => s.engine.sent(now, true, &message),
                    Sent::Lost => s.engine.sent(now, false, &message),
                    Sent::HardReset => {
                        regs().status().write(|w| w.set_if_rx_reset(true));
                        rx_mode();
                        s.engine.hard_reset_received(now);
                        return;
                    }
                };
            }
        }
    }
}

fn interrupt() {
    if !INSTALLED.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: installed (see `Slot`); this interrupt does not nest with itself.
    let s = unsafe { (*SINK.0.get()).assume_init_mut() };
    let status = regs().status().read();
    if status.buf_err() {
        regs().status().write(|w| w.set_buf_err(true));
        rx_mode();
    }
    if status.if_rx_reset() {
        regs().status().write(|w| w.set_if_rx_reset(true));
        rx_mode();
        s.engine.hard_reset_received(now_ms());
    }
    if status.if_rx_act()
        && let Some(message) = take_rx()
    {
        if let Some(ack) = Engine::good_crc(&message) {
            // tInterFrameGap, then GoodCRC well inside tTransmit (195 µs).
            let mut wire = [0; 30];
            let len = ack.encode(&mut wire);
            spin_us(30);
            transmit(SOP0, &wire[..len]);
        }
        let action = s.engine.received(now_ms(), &message);
        run(s, action);
    }
    let now = now_ms();
    if proto::due(s.check_at, now) {
        s.check_at = now.wrapping_add(match s.engine.state() {
            State::Detached => ATTACH_POLL_MS,
            _ => DETACH_POLL_MS,
        });
        check_cc(s, now);
    }
    // SinkTxOK: the source's Rp at 3.0 A puts CC above vRd-1.5 (1.23 V).
    let action = s.engine.timer(now, || {
        sense(regs().config().read().cc_sel(), PortCcCe::V1_23)
    });
    run(s, action);
    s.events |= s.engine.take_events();
    let next = match s.engine.deadline() {
        Some(d) if !proto::due(s.check_at, d) => d,
        _ => s.check_at,
    };
    NEXT.store(next, Ordering::Relaxed);
    ARMED.store(true, Ordering::Release);
}

fn check_cc(s: &mut Shared, now: u32) {
    if s.engine.state() == State::Detached {
        let cc = if sense(CcSel::CC1, PortCcCe::V0_22) {
            CcSel::CC1
        } else if sense(CcSel::CC2, PortCcCe::V0_22) {
            CcSel::CC2
        } else {
            return;
        };
        regs().config().modify(|w| w.set_cc_sel(cc));
        rx_mode();
        s.misses = 0;
        s.engine.attach(now);
        return;
    }
    // Bus-powered boards lose power on detach; self-powered ones see Rp go.
    // Only idle states are sampled, so a check never disturbs a negotiation.
    if !matches!(s.engine.state(), State::Ready | State::NoPd) {
        return;
    }
    if sense(regs().config().read().cc_sel(), PortCcCe::V0_22) {
        s.misses = 0;
    } else {
        s.misses += 1;
        if s.misses >= 2 {
            s.engine.detach();
        }
    }
}

#[ch32_hal::interrupt]
fn USBPD() {
    match critical_section::with(|cs| HANDLER.borrow(cs).get()) {
        Some(handler) => handler(),
        None => USBPD::disable(),
    }
}

/// Run protocol timers that are due. Cheap when nothing is due; call every
/// few milliseconds from any thread-mode loop. Without it, negotiation still
/// completes but no timeout, detach or deferred request is handled.
pub fn service() {
    if ARMED.load(Ordering::Acquire) && proto::due(NEXT.load(Ordering::Relaxed), now_ms()) {
        ARMED.store(false, Ordering::Relaxed);
        USBPD::pend();
    }
}

/// Snapshot of the sink for applications.
#[derive(Clone, Copy, Debug)]
pub struct Status {
    /// Protocol state.
    pub state: State,
    /// Explicit contract, or None for the 5 V Type-C default.
    pub contract: Option<Contract>,
    /// Negotiated Specification Revision (1 = PD 2.0, 2 = PD 3.x).
    pub revision: u8,
    /// Number of source PDOs last offered.
    pub source_pdos: u8,
    /// Hard resets sent or received since start.
    pub hard_resets: u32,
    /// Wanted voltage after capping at the board limit, and current (0 = offered maximum).
    pub target: (u32, u32),
}

/// The USB-PD sink. Owns the USBPD controller and its CC pins.
pub struct Sink {
    _private: (),
}
impl Sink {
    /// Start the PHY on PC14/PC15 and attach if a source is present. Requests
    /// never exceed `max_mv` (use `board::USB_PD_MAX_MV`); the first request
    /// is 5 V. The board must fit 5.1 kOhm Rd on CC1 and CC2. Requires the
    /// 48 MHz clock and the Embassy time driver.
    pub fn start(
        _usbpd: Peri<'static, peripherals::USBPD>,
        cc1: Peri<'static, peripherals::PC14>,
        cc2: Peri<'static, peripherals::PC15>,
        max_mv: u32,
    ) -> Self {
        assert_eq!(
            ch32_hal::rcc::clocks().hclk.0,
            48_000_000,
            "USB-PD BMC timing requires the 48 MHz clock profile"
        );
        assert!(
            (5000..=20000).contains(&max_mv),
            "USB-PD max_mv must be 5000..=20000"
        );
        assert!(
            !critical_section::with(|cs| STARTED.borrow(cs).replace(true)),
            "USB-PD sink already started"
        );
        USBPD::disable();
        let _cc1 = ch32_hal::gpio::Input::new(cc1, ch32_hal::gpio::Pull::None);
        let _cc2 = ch32_hal::gpio::Input::new(cc2, ch32_hal::gpio::Pull::None);
        critical_section::with(|_| {
            pac::RCC.ahbpcenr().modify(|w| w.set_usbpd(true));
            pac::RCC.ahbrstr().modify(|w| w.set_usbpdrst(true));
            pac::RCC.ahbrstr().modify(|w| w.set_usbpdrst(false));
            pac::AFIO.ctlr().modify(|w| {
                w.set_usbpd_in_hvt(true);
                w.set_usbpd_phy_v33(true);
            });
        });
        let r = regs();
        r.config().write(|w| w.set_pd_dma_en(true));
        clear_flags();
        for cc in [CcSel::CC1, CcSel::CC2] {
            port(cc).write(|w| w.set_cc_ce(PortCcCe::V0_66));
        }
        let now = now_ms();
        let mut shared = Shared {
            engine: Engine::new(max_mv),
            check_at: now,
            misses: 0,
            events: 0,
        };
        check_cc(&mut shared, now);
        critical_section::with(|cs| {
            // SAFETY: the interrupt is disabled and nothing else holds the slot.
            unsafe { (*SINK.0.get()).write(shared) };
            INSTALLED.store(true, Ordering::Release);
            // black_box keeps LLVM from turning the only stored value into a
            // direct call from the vector, which would link the engine into
            // every image with the feature enabled.
            HANDLER
                .borrow(cs)
                .set(Some(core::hint::black_box(interrupt as fn())));
            USBPD::unpend();
            // SAFETY: state, buffers and handler are installed before enable.
            unsafe { USBPD::enable() };
            USBPD::pend();
        });
        Self { _private: () }
    }
    fn with<R>(&self, f: impl FnOnce(&mut Shared) -> R) -> R {
        critical_section::with(|_| {
            // SAFETY: a `Sink` exists only after `start` installed the slot;
            // the critical section masks the interrupt (see `Slot`).
            f(unsafe { (*SINK.0.get()).assume_init_mut() })
        })
    }
    /// Want `mv` (capped at the board limit, at least 5 V) and `ma`
    /// (0 = the offered maximum). Returns the effective voltage target. A
    /// running contract is renegotiated from the source's last offer.
    pub fn request(&mut self, mv: u32, ma: u32) -> u32 {
        let (now, target) = self.with(|s| (s.engine.request(mv, ma), s.engine.target().0));
        if now {
            USBPD::pend();
        }
        target
    }
    /// Run due timers; see [`service`].
    pub fn poll(&mut self) {
        service();
    }
    /// Current state, contract and counters.
    pub fn status(&self) -> Status {
        self.with(|s| Status {
            state: s.engine.state(),
            contract: s.engine.contract(),
            revision: s.engine.revision(),
            source_pdos: s.engine.capabilities().len() as u8,
            hard_resets: s.engine.hard_resets(),
            target: s.engine.target(),
        })
    }
    /// The `index`th PDO of the last Source_Capabilities, raw and decoded.
    pub fn source_pdo(&self, index: usize) -> Option<(u32, Pdo)> {
        self.with(|s| {
            let raw = *s.engine.capabilities().get(index)?;
            Some((raw, Pdo::decode(raw)))
        })
    }
    /// Return and clear [`event`] bits accumulated since the last call,
    /// including [`event::HARD_RESET`]: from then on VBUS is back at 5 V.
    pub fn take_events(&mut self) -> u32 {
        self.with(|s| core::mem::take(&mut s.events) | s.engine.take_events())
    }
}
