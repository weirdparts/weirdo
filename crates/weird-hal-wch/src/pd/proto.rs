//! Compact USB-PD sink protocol: message encoding and a fixed-PDO sink state
//! machine, written from the USB PD 3.1 specification (chapters 6 and 8).
//!
//! The engine is pure: the PHY driver feeds it received messages, transmit
//! results, hard-reset signalling and the time in milliseconds, and performs
//! the [`Action`] it returns. It never requests a PDO above `max_mv`, never
//! requests anything but a fixed supply, and treats every hard reset, soft
//! reset, new capability offer and detach as the end of the current contract.

/// Control message types (header bits 4..0 with no data objects), named as
/// in the specification.
#[allow(missing_docs)]
pub mod control {
    pub const GOOD_CRC: u8 = 1;
    pub const GOTO_MIN: u8 = 2;
    pub const ACCEPT: u8 = 3;
    pub const REJECT: u8 = 4;
    pub const PING: u8 = 5;
    pub const PS_RDY: u8 = 6;
    pub const GET_SOURCE_CAP: u8 = 7;
    pub const GET_SINK_CAP: u8 = 8;
    pub const WAIT: u8 = 12;
    pub const SOFT_RESET: u8 = 13;
    pub const NOT_SUPPORTED: u8 = 16;
}
/// Data message types, named as in the specification.
#[allow(missing_docs)]
pub mod data {
    pub const SOURCE_CAPABILITIES: u8 = 1;
    pub const REQUEST: u8 = 2;
    pub const BIST: u8 = 3;
    pub const SINK_CAPABILITIES: u8 = 4;
    pub const VENDOR_DEFINED: u8 = 15;
}

/// Specification Revision field values.
pub const REV20: u8 = 1;
/// PD 3.0/3.1.
pub const REV30: u8 = 2;

/// SinkWaitCapTimer, 310..620 ms.
pub const SINK_WAIT_CAP_MS: u32 = 465;
/// SenderResponseTimer, 24..30 ms.
pub const SENDER_RESPONSE_MS: u32 = 27;
/// PSTransitionTimer, 450..550 ms.
pub const PS_TRANSITION_MS: u32 = 500;
/// SinkRequestTimer after Wait, at least 100 ms.
pub const SINK_REQUEST_MS: u32 = 100;
/// After a hard reset the source removes VBUS (tSrcRecover up to 1 s), turns
/// it back on (tSrcTurnOn) and only then restarts capability messages.
pub const HARD_RESET_RECOVERY_MS: u32 = 1000 + 275 + 620;
/// Retry interval for a sink-initiated request while the source signals SinkTxNG.
pub const SINK_TX_RETRY_MS: u32 = 5;
/// nHardResetCount: hard resets attempted before giving up on PD.
pub const HARD_RESET_COUNT: u8 = 2;

/// A PD message without the CRC: header and up to seven data objects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// 16-bit message header.
    pub header: u16,
    /// Data objects; the header's count is authoritative.
    pub objects: [u32; 7],
}
impl Message {
    /// A message with header fields for a sink/UFP port.
    pub fn new(kind: u8, revision: u8, id: u8, objects: &[u32]) -> Self {
        let mut message = Self {
            header: u16::from(kind & 31)
                | u16::from(revision & 3) << 6
                | u16::from(id & 7) << 9
                | (objects.len() as u16 & 7) << 12,
            objects: [0; 7],
        };
        message.objects[..objects.len()].copy_from_slice(objects);
        message
    }
    /// Message type, bits 4..0.
    pub fn kind(&self) -> u8 {
        (self.header & 31) as u8
    }
    /// Specification Revision, bits 7..6.
    pub fn revision(&self) -> u8 {
        (self.header >> 6 & 3) as u8
    }
    /// MessageID, bits 11..9.
    pub fn id(&self) -> u8 {
        (self.header >> 9 & 7) as u8
    }
    /// Number of data objects, bits 14..12.
    pub fn count(&self) -> usize {
        usize::from(self.header >> 12 & 7)
    }
    /// Extended message, bit 15.
    pub fn extended(&self) -> bool {
        self.header & 0x8000 != 0
    }
    /// Control message: no data objects and not extended.
    pub fn is_control(&self, kind: u8) -> bool {
        self.count() == 0 && !self.extended() && self.kind() == kind
    }
    /// Data message of this type.
    pub fn is_data(&self, kind: u8) -> bool {
        self.count() > 0 && !self.extended() && self.kind() == kind
    }
    /// Data objects in use.
    pub fn data(&self) -> &[u32] {
        &self.objects[..self.count()]
    }
    /// Little-endian wire bytes; returns the length (2 + 4 per object).
    pub fn encode(&self, out: &mut [u8; 30]) -> usize {
        out[..2].copy_from_slice(&self.header.to_le_bytes());
        for (i, object) in self.data().iter().enumerate() {
            out[2 + 4 * i..6 + 4 * i].copy_from_slice(&object.to_le_bytes());
        }
        2 + 4 * self.count()
    }
    /// Parse received bytes without the CRC. Extended messages keep only
    /// their header; a length that disagrees with the header is refused.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let header = u16::from_le_bytes([*bytes.first()?, *bytes.get(1)?]);
        let mut message = Self {
            header,
            objects: [0; 7],
        };
        if message.extended() {
            return Some(message);
        }
        if bytes.len() != 2 + 4 * message.count() {
            return None;
        }
        let count = message.count();
        for (i, object) in message.objects[..count].iter_mut().enumerate() {
            *object = u32::from_le_bytes(bytes[2 + 4 * i..6 + 4 * i].try_into().unwrap());
        }
        Some(message)
    }
}

/// A decoded source Power Data Object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pdo {
    /// Fixed supply.
    Fixed {
        /// Voltage.
        mv: u32,
        /// Maximum current.
        ma: u32,
    },
    /// Variable (non-battery) supply range.
    Variable {
        /// Minimum voltage.
        min_mv: u32,
        /// Maximum voltage.
        max_mv: u32,
        /// Maximum current.
        ma: u32,
    },
    /// Battery supply range.
    Battery {
        /// Minimum voltage.
        min_mv: u32,
        /// Maximum voltage.
        max_mv: u32,
        /// Maximum power.
        mw: u32,
    },
    /// SPR programmable power supply range.
    Pps {
        /// Minimum voltage.
        min_mv: u32,
        /// Maximum voltage.
        max_mv: u32,
        /// Maximum current.
        ma: u32,
    },
    /// Another augmented PDO (EPR or SPR AVS), raw.
    Other(u32),
}
impl Pdo {
    /// Decode a raw source PDO.
    pub fn decode(raw: u32) -> Self {
        let bits = |shift: u32, width: u32| raw >> shift & ((1 << width) - 1);
        match raw >> 30 {
            0 => Self::Fixed {
                mv: bits(10, 10) * 50,
                ma: bits(0, 10) * 10,
            },
            1 => Self::Battery {
                max_mv: bits(20, 10) * 50,
                min_mv: bits(10, 10) * 50,
                mw: bits(0, 10) * 250,
            },
            2 => Self::Variable {
                max_mv: bits(20, 10) * 50,
                min_mv: bits(10, 10) * 50,
                ma: bits(0, 10) * 10,
            },
            _ if bits(28, 2) == 0 => Self::Pps {
                max_mv: bits(17, 8) * 100,
                min_mv: bits(8, 8) * 100,
                ma: bits(0, 7) * 50,
            },
            _ => Self::Other(raw),
        }
    }
}

/// A sink fixed-supply PDO for Sink_Capabilities, USB communications capable.
pub fn sink_fixed_pdo(mv: u32, ma: u32) -> u32 {
    1 << 26 | (mv / 50).min(1023) << 10 | (ma / 10).min(1023)
}
/// A fixed-supply Request Data Object: no USB suspend, USB communications capable.
pub fn fixed_request(position: u8, ma: u32, max_ma: u32, mismatch: bool) -> u32 {
    u32::from(position & 7) << 28
        | u32::from(mismatch) << 26
        | 1 << 25
        | 1 << 24
        | (ma / 10).min(1023) << 10
        | (max_ma / 10).min(1023)
}

/// Fixed PDO selected for a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// One-based object position in Source_Capabilities.
    pub position: u8,
    /// Supply voltage.
    pub mv: u32,
    /// Operating current requested.
    pub ma: u32,
    /// The source cannot meet the sink's wanted voltage or current.
    pub mismatch: bool,
}
/// Choose the highest fixed PDO not above `min(want_mv, max_mv)`. `want_ma`
/// of 0 takes the PDO's maximum current. Position 1 must be vSafe5V; offers
/// without it select nothing.
pub fn select(caps: &[u32], max_mv: u32, want_mv: u32, want_ma: u32) -> Option<Selection> {
    if !matches!(
        caps.first().map(|p| Pdo::decode(*p)),
        Some(Pdo::Fixed { mv: 5000, .. })
    ) {
        return None;
    }
    let limit = want_mv.min(max_mv);
    let mut best: Option<(u8, u32, u32)> = None;
    for (i, raw) in caps.iter().enumerate() {
        if let Pdo::Fixed { mv, ma } = Pdo::decode(*raw)
            && mv != 0
            && mv <= limit
            && best.is_none_or(|b| mv > b.1)
        {
            best = Some((i as u8 + 1, mv, ma));
        }
    }
    let (position, mv, max) = best?;
    let ma = if want_ma == 0 { max } else { want_ma.min(max) };
    Some(Selection {
        position,
        mv,
        ma,
        mismatch: mv < want_mv.min(max_mv) || want_ma > max,
    })
}

/// Sink protocol state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    /// No source on CC.
    Detached = 0,
    /// Waiting for Source_Capabilities.
    WaitCapabilities = 1,
    /// Request sent, waiting for Accept.
    WaitAccept = 2,
    /// Accepted, waiting for PS_RDY.
    Transition = 3,
    /// Explicit contract in place.
    Ready = 4,
    /// The source did not respond to PD after repeated hard resets; Type-C
    /// default power (5 V) only, until detach.
    NoPd = 5,
}

/// An explicit contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contract {
    /// One-based PDO position.
    pub position: u8,
    /// Fixed supply voltage.
    pub mv: u32,
    /// Requested operating current.
    pub ma: u32,
}

/// What the PHY driver must do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing.
    None,
    /// Transmit on SOP and report the GoodCRC outcome with [`Engine::sent`].
    Send(Message),
    /// Signal Hard Reset, then call [`Engine::hard_reset_sent`].
    HardReset,
}

/// Event bits accumulated until read with [`Engine::take_events`].
pub mod event {
    /// A new explicit contract is in place.
    pub const CONTRACT: u32 = 1;
    /// A hard reset was sent or received; the source returns to 5 V.
    pub const HARD_RESET: u32 = 2;
    /// Source_Capabilities received.
    pub const CAPABILITIES: u32 = 4;
    /// The source left CC.
    pub const DETACHED: u32 = 8;
    /// The source rejected or deferred a request.
    pub const REJECTED: u32 = 16;
    /// The source sent Soft_Reset, or a transmission failed.
    pub const SOFT_RESET: u32 = 32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    /// A request is due when SinkTxOK allows (PD 3) or at once (PD 2).
    Request,
    /// Retry after Wait.
    RequestAt(u32),
}

/// Fixed-PDO sink policy and protocol state.
#[derive(Clone, Debug)]
pub struct Engine {
    state: State,
    max_mv: u32,
    want_mv: u32,
    want_ma: u32,
    revision: u8,
    tx_id: u8,
    rx_id: Option<u8>,
    caps: [u32; 7],
    caps_len: u8,
    selection: Option<Selection>,
    contract: Option<Contract>,
    deadline: Option<u32>,
    pending: Option<Pending>,
    /// Retry with vSafe5V after a rejected first request.
    fallback: bool,
    /// The last transmission was a Soft_Reset.
    soft_reset_sent: bool,
    hard_resets_tried: u8,
    hard_resets: u32,
    events: u32,
}

fn after(now: u32, ms: u32) -> Option<u32> {
    Some(now.wrapping_add(ms))
}
/// Whether `deadline` has passed at `now`, allowing for counter wrap.
pub fn due(deadline: u32, now: u32) -> bool {
    now.wrapping_sub(deadline) < 1 << 31
}

impl Engine {
    /// A detached sink that never requests more than `max_mv`. It starts out
    /// asking for 5 V at the offered maximum current.
    pub const fn new(max_mv: u32) -> Self {
        Self {
            state: State::Detached,
            max_mv: if max_mv < 5000 { 5000 } else { max_mv },
            want_mv: 5000,
            want_ma: 0,
            revision: REV30,
            tx_id: 0,
            rx_id: None,
            caps: [0; 7],
            caps_len: 0,
            selection: None,
            contract: None,
            deadline: None,
            pending: None,
            fallback: false,
            soft_reset_sent: false,
            hard_resets_tried: 0,
            hard_resets: 0,
            events: 0,
        }
    }
    /// Current protocol state.
    pub fn state(&self) -> State {
        self.state
    }
    /// Explicit contract, or None for the 5 V Type-C default.
    pub fn contract(&self) -> Option<Contract> {
        self.contract
    }
    /// Last offered source PDOs.
    pub fn capabilities(&self) -> &[u32] {
        &self.caps[..usize::from(self.caps_len)]
    }
    /// Negotiated Specification Revision (REV20 or REV30).
    pub fn revision(&self) -> u8 {
        self.revision
    }
    /// Hard resets sent or received since start.
    pub fn hard_resets(&self) -> u32 {
        self.hard_resets
    }
    /// Highest voltage ever requested.
    pub fn max_mv(&self) -> u32 {
        self.max_mv
    }
    /// The wanted voltage and current (0 = offered maximum), after capping.
    pub fn target(&self) -> (u32, u32) {
        (self.want_mv, self.want_ma)
    }
    /// The earliest time [`Engine::timer`] has work to do.
    /// [`Engine::request`] returns true when it needs a call at once instead.
    pub fn deadline(&self) -> Option<u32> {
        let retry = match self.pending {
            Some(Pending::RequestAt(at)) => Some(at),
            _ => None,
        };
        match (self.deadline, retry) {
            (Some(d), Some(r)) => Some(if due(d, r) { d } else { r }),
            (d, r) => d.or(r),
        }
    }
    /// Return and clear accumulated [`event`] bits.
    pub fn take_events(&mut self) -> u32 {
        core::mem::take(&mut self.events)
    }
    fn message(&self, kind: u8, objects: &[u32]) -> Message {
        Message::new(kind, self.revision, self.tx_id, objects)
    }
    fn end_contract(&mut self) {
        self.contract = None;
        self.selection = None;
        self.pending = None;
    }
    fn wait_capabilities(&mut self, now: u32, ms: u32) {
        self.state = State::WaitCapabilities;
        self.deadline = after(now, ms);
    }
    fn reset_protocol(&mut self) {
        self.tx_id = 0;
        self.rx_id = None;
        self.soft_reset_sent = false;
    }
    /// A source pulled CC up.
    pub fn attach(&mut self, now: u32) {
        self.reset_protocol();
        self.end_contract();
        self.hard_resets_tried = 0;
        self.fallback = false;
        self.revision = REV30;
        self.wait_capabilities(now, SINK_WAIT_CAP_MS);
    }
    /// The source left CC.
    pub fn detach(&mut self) {
        self.reset_protocol();
        self.end_contract();
        self.state = State::Detached;
        self.deadline = None;
        self.caps_len = 0;
        self.events |= event::DETACHED;
    }
    /// Change the wanted voltage and current (0 mA = offered maximum). The
    /// voltage is capped at `max_mv`; [`Engine::target`] reports the result.
    /// With a contract in place the source's last offer is re-evaluated, and
    /// a new Request is sent from the next [`Engine::timer`] call; returns
    /// true when that call is due at once.
    pub fn request(&mut self, mv: u32, ma: u32) -> bool {
        self.want_mv = mv.clamp(5000, self.max_mv);
        self.want_ma = ma;
        self.fallback = false;
        if self.state == State::Ready && self.pending.is_none() {
            self.pending = Some(Pending::Request);
            return true;
        }
        false
    }
    fn send_request(&mut self, now: u32) -> Action {
        let (want_mv, want_ma) = if self.fallback {
            (5000, 0)
        } else {
            (self.want_mv, self.want_ma)
        };
        let Some(selection) = select(self.capabilities(), self.max_mv, want_mv, want_ma) else {
            // Malformed offer without vSafe5V: answer nothing. The source's
            // SenderResponseTimer then resets it to the 5 V default.
            self.wait_capabilities(now, SINK_WAIT_CAP_MS);
            return Action::None;
        };
        self.selection = Some(selection);
        self.state = State::WaitAccept;
        self.deadline = None;
        let rdo = fixed_request(
            selection.position,
            selection.ma,
            selection.ma,
            selection.mismatch,
        );
        Action::Send(self.message(data::REQUEST, &[rdo]))
    }
    fn refuse(&self) -> Action {
        // PD 2.0 answers unrecognized messages with Reject; PD 3.0 with Not_Supported.
        let kind = if self.revision >= REV30 {
            control::NOT_SUPPORTED
        } else {
            control::REJECT
        };
        Action::Send(self.message(kind, &[]))
    }
    /// The GoodCRC acknowledging a received message, which the driver must
    /// send before acting on it. Returns None for a GoodCRC itself.
    pub fn good_crc(received: &Message) -> Option<Message> {
        if received.is_control(control::GOOD_CRC) {
            return None;
        }
        let revision = received.revision().clamp(REV20, REV30);
        Some(Message::new(
            control::GOOD_CRC,
            revision,
            received.id(),
            &[],
        ))
    }
    /// Process a received SOP message the driver has already acknowledged.
    pub fn received(&mut self, now: u32, message: &Message) -> Action {
        if message.is_control(control::GOOD_CRC) || self.state == State::Detached {
            return Action::None;
        }
        let soft_reset = message.is_control(control::SOFT_RESET);
        if !soft_reset && self.rx_id == Some(message.id()) {
            // A retransmission whose GoodCRC the source missed.
            return Action::None;
        }
        self.rx_id = Some(message.id());
        if soft_reset {
            self.end_contract();
            self.tx_id = 0;
            self.events |= event::SOFT_RESET;
            self.wait_capabilities(now, SINK_WAIT_CAP_MS);
            return Action::Send(self.message(control::ACCEPT, &[]));
        }
        if message.is_data(data::SOURCE_CAPABILITIES) {
            self.revision = message.revision().clamp(REV20, REV30);
            let caps = message.data();
            self.caps[..caps.len()].copy_from_slice(caps);
            self.caps_len = caps.len() as u8;
            self.events |= event::CAPABILITIES;
            // A new offer replaces any contract; the source keeps the old
            // voltage until it accepts a new request.
            self.contract = None;
            self.pending = None;
            return self.send_request(now);
        }
        match self.state {
            State::WaitAccept if message.is_control(control::ACCEPT) => {
                self.state = State::Transition;
                self.contract = None;
                self.deadline = after(now, PS_TRANSITION_MS);
                Action::None
            }
            State::WaitAccept
                if message.is_control(control::REJECT) || message.is_control(control::WAIT) =>
            {
                self.events |= event::REJECTED;
                self.selection = None;
                if message.is_control(control::WAIT) && self.contract.is_some() {
                    self.state = State::Ready;
                    self.deadline = None;
                    self.pending = Some(Pending::RequestAt(now.wrapping_add(SINK_REQUEST_MS)));
                    Action::None
                } else if self.contract.is_some() {
                    self.state = State::Ready;
                    self.deadline = None;
                    Action::None
                } else if !self.fallback {
                    // No contract to keep: fall back to vSafe5V at once.
                    self.fallback = true;
                    self.send_request(now)
                } else {
                    self.wait_capabilities(now, SINK_WAIT_CAP_MS);
                    Action::None
                }
            }
            State::Transition if message.is_control(control::PS_RDY) => {
                let s = self.selection.take().unwrap_or(Selection {
                    position: 1,
                    mv: 5000,
                    ma: 0,
                    mismatch: false,
                });
                self.contract = Some(Contract {
                    position: s.position,
                    mv: s.mv,
                    ma: s.ma,
                });
                self.state = State::Ready;
                self.deadline = None;
                self.hard_resets_tried = 0;
                self.events |= event::CONTRACT;
                Action::None
            }
            State::Ready => self.ready(message),
            // Anything else during a negotiation is left unanswered; the
            // running timer recovers through a hard reset if needed.
            _ => Action::None,
        }
    }
    fn ready(&mut self, message: &Message) -> Action {
        if message.is_control(control::GET_SINK_CAP) {
            let mut pdos = [sink_fixed_pdo(5000, 100); 2];
            let mut count = 1;
            let (mv, ma) = self.contract.map_or((5000, 100), |c| (c.mv, c.ma));
            pdos[0] = sink_fixed_pdo(5000, if mv == 5000 { ma } else { 100 });
            if mv > 5000 {
                pdos[1] = sink_fixed_pdo(mv, ma);
                count = 2;
            }
            return Action::Send(self.message(data::SINK_CAPABILITIES, &pdos[..count]));
        }
        if message.is_control(control::PING)
            || message.is_data(data::BIST)
            || (self.revision < REV30
                && (message.extended() || message.is_data(data::VENDOR_DEFINED)))
            || message.is_control(control::ACCEPT)
            || message.is_control(control::REJECT)
            || message.is_control(control::PS_RDY)
            || message.is_control(control::WAIT)
            || message.is_control(control::NOT_SUPPORTED)
        {
            // Ignored: PD 2.0 drops unsupported VDMs and extended messages.
            return Action::None;
        }
        // Role swaps, GotoMin, Get_Source_Cap, VDMs and other PD 3 messages.
        self.refuse()
    }
    /// The result of the last [`Action::Send`]: whether GoodCRC arrived
    /// within the retries. A lost Request, Accept or reply triggers Soft_Reset;
    /// a lost Soft_Reset triggers a hard reset.
    pub fn sent(&mut self, now: u32, acknowledged: bool, message: &Message) -> Action {
        let soft_reset = message.is_control(control::SOFT_RESET);
        if acknowledged {
            self.tx_id = (self.tx_id + 1) & 7;
            self.soft_reset_sent = false;
            if message.is_data(data::REQUEST) && self.state == State::WaitAccept {
                self.deadline = after(now, SENDER_RESPONSE_MS);
            }
            if soft_reset {
                self.wait_capabilities(now, SINK_WAIT_CAP_MS);
            }
            return Action::None;
        }
        if soft_reset || self.soft_reset_sent || self.state == State::Transition {
            return Action::HardReset;
        }
        self.end_contract();
        self.reset_protocol();
        self.soft_reset_sent = true;
        self.events |= event::SOFT_RESET;
        self.state = State::WaitCapabilities;
        self.deadline = None;
        Action::Send(self.message(control::SOFT_RESET, &[]))
    }
    /// The PHY received Hard Reset signalling.
    pub fn hard_reset_received(&mut self, now: u32) {
        self.hard_reset(now);
    }
    /// Hard Reset signalling went out.
    pub fn hard_reset_sent(&mut self, now: u32) {
        self.hard_resets_tried = self.hard_resets_tried.saturating_add(1);
        self.hard_reset(now);
    }
    fn hard_reset(&mut self, now: u32) {
        self.reset_protocol();
        self.end_contract();
        self.hard_resets += 1;
        self.events |= event::HARD_RESET;
        self.revision = REV30;
        self.fallback = false;
        self.wait_capabilities(now, HARD_RESET_RECOVERY_MS);
    }
    /// Run expired timers and deferred requests. `sink_tx_ok` reports the
    /// source's SinkTxOK Rp; PD 3 sinks start a request only while it is set.
    pub fn timer(&mut self, now: u32, sink_tx_ok: impl FnOnce() -> bool) -> Action {
        if let Some(deadline) = self.deadline
            && due(deadline, now)
        {
            self.deadline = None;
            return match self.state {
                State::WaitCapabilities if self.hard_resets_tried >= HARD_RESET_COUNT => {
                    self.state = State::NoPd;
                    Action::None
                }
                State::WaitCapabilities | State::WaitAccept | State::Transition => {
                    Action::HardReset
                }
                _ => Action::None,
            };
        }
        let due_now = match self.pending {
            Some(Pending::Request) => true,
            Some(Pending::RequestAt(at)) => due(at, now),
            None => false,
        };
        if due_now && self.state == State::Ready {
            if self.revision >= REV30 && !sink_tx_ok() {
                // The source holds SinkTxNG: retry shortly.
                self.pending = Some(Pending::RequestAt(now.wrapping_add(SINK_TX_RETRY_MS)));
                return Action::None;
            }
            self.pending = None;
            let current = self.contract.map(|c| (c.position, c.ma));
            let wanted = select(self.capabilities(), self.max_mv, self.want_mv, self.want_ma);
            if wanted.map(|s| (s.position, s.ma)) == current {
                return Action::None;
            }
            return self.send_request(now);
        }
        if self.state != State::Ready {
            self.pending = None;
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    const FIXED_5V_3A: u32 = 0x0001_912c;
    fn fixed(mv: u32, ma: u32) -> u32 {
        ((mv / 50) << 10) | (ma / 10)
    }
    fn pps(min_mv: u32, max_mv: u32, ma: u32) -> u32 {
        (3 << 30) | ((max_mv / 100) << 17) | ((min_mv / 100) << 8) | (ma / 50)
    }

    /// A PD source exchanging messages with the engine, including GoodCRC
    /// and MessageID bookkeeping on both sides.
    struct Source {
        engine: Engine,
        now: u32,
        source_id: u8,
        revision: u8,
        /// Messages the sink transmitted, in order.
        sent: Vec<Message>,
        /// GoodCRCs the sink returned, by acknowledged MessageID.
        acks: Vec<u8>,
        hard_resets: u32,
        /// Drop GoodCRC for this many sink transmissions.
        lose: u32,
    }
    impl Source {
        fn new(max_mv: u32, revision: u8) -> Self {
            let mut engine = Engine::new(max_mv);
            engine.attach(0);
            Self {
                engine,
                now: 0,
                source_id: 0,
                revision,
                sent: Vec::new(),
                acks: Vec::new(),
                hard_resets: 0,
                lose: 0,
            }
        }
        fn run(&mut self, mut action: Action) {
            loop {
                match action {
                    Action::None => return,
                    Action::HardReset => {
                        self.hard_resets += 1;
                        self.source_id = 0;
                        self.engine.hard_reset_sent(self.now);
                        return;
                    }
                    Action::Send(message) => {
                        let mut wire = [0; 30];
                        let len = message.encode(&mut wire);
                        let decoded = Message::decode(&wire[..len]).unwrap();
                        assert_eq!(decoded, message);
                        // Sink/UFP role bits are always zero.
                        assert_eq!(message.header & (1 << 8 | 1 << 5), 0);
                        self.sent.push(message);
                        let ok = if self.lose > 0 {
                            self.lose -= 1;
                            false
                        } else {
                            true
                        };
                        action = self.engine.sent(self.now, ok, &message);
                    }
                }
            }
        }
        fn send(&mut self, kind: u8, objects: &[u32]) {
            let message = Message::new(kind, self.revision, self.source_id, objects);
            self.deliver(message);
            self.source_id = (self.source_id + 1) & 7;
        }
        fn deliver(&mut self, message: Message) {
            let ack = Engine::good_crc(&message).unwrap();
            assert!(ack.is_control(control::GOOD_CRC));
            assert_eq!(ack.id(), message.id());
            self.acks.push(ack.id());
            let action = self.engine.received(self.now, &message);
            self.run(action);
        }
        fn advance(&mut self, ms: u32) {
            self.now = self.now.wrapping_add(ms);
            let action = self.engine.timer(self.now, || true);
            self.run(action);
        }
        fn last(&self) -> &Message {
            self.sent.last().unwrap()
        }
    }

    #[test]
    fn headers_and_objects_round_trip() {
        let m = Message::new(data::SOURCE_CAPABILITIES, REV30, 5, &[FIXED_5V_3A, 2]);
        assert_eq!(m.header, 0x2000 | 5 << 9 | 2 << 6 | 1);
        let mut wire = [0; 30];
        assert_eq!(m.encode(&mut wire), 10);
        assert_eq!(&wire[..6], &[0x81, 0x2a, 0x2c, 0x91, 0x01, 0x00]);
        assert_eq!(Message::decode(&wire[..10]), Some(m));
        assert_eq!(Message::decode(&wire[..9]), None);
        assert_eq!(Message::decode(&wire[..1]), None);
        let extended = Message::decode(&[0x91, 0x90, 1, 2, 3]).unwrap();
        assert!(extended.extended() && extended.data().len() == 1);
        assert_eq!(
            Message::new(control::GOOD_CRC, REV20, 3, &[]).header,
            0x0641
        );
    }

    #[test]
    fn pdo_and_rdo_fields() {
        assert_eq!(Pdo::decode(FIXED_5V_3A), Pdo::Fixed { mv: 5000, ma: 3000 });
        assert_eq!(
            Pdo::decode(pps(3300, 11000, 3000)),
            Pdo::Pps {
                min_mv: 3300,
                max_mv: 11000,
                ma: 3000
            }
        );
        assert_eq!(
            Pdo::decode(2 << 30 | 240 << 20 | 100 << 10 | 150),
            Pdo::Variable {
                min_mv: 5000,
                max_mv: 12000,
                ma: 1500
            }
        );
        assert!(matches!(Pdo::decode(1 << 30), Pdo::Battery { .. }));
        assert!(matches!(Pdo::decode(3 << 30 | 1 << 28), Pdo::Other(_)));
        let rdo = fixed_request(2, 1500, 1500, false);
        assert_eq!(rdo >> 28, 2);
        assert_eq!(rdo >> 10 & 1023, 150);
        assert_eq!(rdo & 1023, 150);
        assert_eq!(rdo >> 24 & 7, 3);
        assert_eq!(fixed_request(1, 0, 0, true) >> 26 & 1, 1);
        assert_eq!(sink_fixed_pdo(5000, 500), 1 << 26 | 100 << 10 | 50);
    }

    #[test]
    fn selection_never_exceeds_the_board_limit() {
        let caps = [
            fixed(5000, 3000),
            fixed(9000, 3000),
            fixed(15000, 3000),
            fixed(20000, 2250),
            pps(3300, 21000, 3000),
        ];
        let s = select(&caps, 5000, 20000, 0).unwrap();
        assert_eq!((s.position, s.mv, s.ma, s.mismatch), (1, 5000, 3000, false));
        let s = select(&caps, 12000, 20000, 1000).unwrap();
        assert_eq!((s.position, s.mv, s.ma), (2, 9000, 1000));
        let s = select(&caps, 20000, 20000, 3000).unwrap();
        assert_eq!((s.position, s.mv, s.ma, s.mismatch), (4, 20000, 2250, true));
        // Every possible limit and want: never above min(limit, want).
        for limit in (5000..=20000).step_by(50) {
            for want in [5000, 9000, 12000, 20000] {
                let s = select(&caps, limit, want, 0).unwrap();
                assert!(s.mv <= limit && s.mv <= want.max(5000));
            }
        }
        assert_eq!(select(&[fixed(9000, 3000)], 20000, 9000, 0), None);
        assert_eq!(select(&[], 20000, 9000, 0), None);
    }

    #[test]
    fn negotiates_5v_with_a_5v_only_source() {
        let mut src = Source::new(5000, REV30);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        let request = *src.last();
        assert!(request.is_data(data::REQUEST));
        assert_eq!(request.data()[0] >> 28, 1);
        assert_eq!(request.revision(), REV30);
        assert_eq!(src.engine.state(), State::WaitAccept);
        assert_eq!(src.engine.deadline(), Some(SENDER_RESPONSE_MS));
        src.advance(1);
        src.send(control::ACCEPT, &[]);
        assert_eq!(src.engine.state(), State::Transition);
        assert_eq!(src.engine.contract(), None);
        src.advance(100);
        src.send(control::PS_RDY, &[]);
        assert_eq!(
            src.engine.contract(),
            Some(Contract {
                position: 1,
                mv: 5000,
                ma: 3000
            })
        );
        assert_eq!(src.engine.state(), State::Ready);
        let events = src.engine.take_events();
        assert_eq!(events, event::CAPABILITIES | event::CONTRACT);
        assert_eq!(src.engine.take_events(), 0);
        assert_eq!(src.acks, [0, 1, 2]);
        assert_eq!(src.engine.deadline(), None);
        // A higher voltage request is capped at the board limit and changes nothing.
        assert!(src.engine.request(20000, 0));
        assert_eq!(src.engine.target(), (5000, 0));
        src.advance(10);
        assert_eq!(src.sent.len(), 1);
    }

    #[test]
    fn requests_the_highest_allowed_voltage_and_renegotiates() {
        let caps = [fixed(5000, 3000), fixed(9000, 3000), fixed(15000, 2000)];
        let mut src = Source::new(9000, REV20);
        src.engine.request(20000, 1000);
        src.send(data::SOURCE_CAPABILITIES, &caps);
        assert_eq!(src.last().data()[0] >> 28, 2);
        assert_eq!(src.last().revision(), REV20);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 9000);
        // The application lowers its target: a new Request from the stored offer.
        src.engine.request(5000, 500);
        src.advance(1);
        assert_eq!(src.last().data()[0] >> 28, 1);
        assert_eq!(src.last().id(), 1);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 5000);
        // Get_Sink_Cap is answered; PD 2.0 rejects a swap and ignores a VDM.
        src.send(control::GET_SINK_CAP, &[]);
        assert!(src.last().is_data(data::SINK_CAPABILITIES));
        src.send(10, &[]);
        assert!(src.last().is_control(control::REJECT));
        let count = src.sent.len();
        src.send(data::VENDOR_DEFINED, &[0xff00_8001]);
        src.send(control::PING, &[]);
        assert_eq!(src.sent.len(), count);
    }

    #[test]
    fn pd3_refuses_unsupported_messages_and_waits_for_sink_tx_ok() {
        let mut src = Source::new(20000, REV30);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A, fixed(9000, 2000)]);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 5000);
        src.send(data::VENDOR_DEFINED, &[0xff00_8001]);
        assert!(src.last().is_control(control::NOT_SUPPORTED));
        src.send(control::GET_SOURCE_CAP, &[]);
        assert!(src.last().is_control(control::NOT_SUPPORTED));
        let count = src.sent.len();
        src.engine.request(9000, 0);
        assert_eq!(src.engine.timer(src.now, || false), Action::None);
        assert_eq!(src.sent.len(), count);
        assert_eq!(src.engine.deadline(), Some(src.now + SINK_TX_RETRY_MS));
        src.advance(SINK_TX_RETRY_MS);
        assert_eq!(src.last().data()[0] >> 28, 2);
    }

    #[test]
    fn retransmissions_are_acknowledged_once_processed() {
        let mut src = Source::new(5000, REV30);
        let caps = Message::new(data::SOURCE_CAPABILITIES, REV30, 0, &[FIXED_5V_3A]);
        src.deliver(caps);
        src.deliver(caps);
        assert_eq!(src.acks, [0, 0]);
        assert_eq!(src.sent.len(), 1);
    }

    #[test]
    fn timeouts_lead_to_hard_reset_and_give_up_after_two() {
        let mut src = Source::new(5000, REV30);
        src.advance(SINK_WAIT_CAP_MS - 1);
        assert_eq!(src.hard_resets, 0);
        src.advance(1);
        assert_eq!(src.hard_resets, 1);
        assert_eq!(src.engine.take_events(), event::HARD_RESET);
        src.advance(HARD_RESET_RECOVERY_MS);
        assert_eq!(src.hard_resets, 2);
        src.advance(HARD_RESET_RECOVERY_MS);
        assert_eq!(src.engine.state(), State::NoPd);
        assert_eq!(src.engine.deadline(), None);
        assert_eq!(src.hard_resets, 2);
        // A source that starts talking later is still served.
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        assert!(src.last().is_data(data::REQUEST));

        // No Accept within SenderResponseTimer, or no PS_RDY: hard reset.
        let mut src = Source::new(5000, REV30);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        src.advance(SENDER_RESPONSE_MS);
        assert_eq!(src.hard_resets, 1);
        assert_eq!(src.engine.state(), State::WaitCapabilities);
        src.source_id = 0;
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        assert_eq!(src.last().id(), 0);
        src.send(control::ACCEPT, &[]);
        src.advance(PS_TRANSITION_MS);
        assert_eq!(src.hard_resets, 2);
        assert_eq!(src.engine.contract(), None);
    }

    #[test]
    fn hard_and_soft_resets_end_the_contract() {
        let mut src = Source::new(9000, REV30);
        src.engine.request(9000, 0);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A, fixed(9000, 2000)]);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 9000);
        src.engine.take_events();
        src.engine.hard_reset_received(src.now);
        assert_eq!(src.engine.contract(), None);
        assert_eq!(src.engine.state(), State::WaitCapabilities);
        assert_eq!(src.engine.hard_resets(), 1);
        assert_eq!(src.engine.take_events(), event::HARD_RESET);
        // MessageIDs restart at zero on both sides.
        src.source_id = 0;
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A, fixed(9000, 2000)]);
        assert_eq!(src.last().id(), 0);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        src.source_id = 0;
        src.send(control::SOFT_RESET, &[]);
        assert!(src.last().is_control(control::ACCEPT));
        assert_eq!(src.last().id(), 0);
        assert_eq!(src.engine.contract(), None);
        assert_eq!(src.engine.state(), State::WaitCapabilities);
        // A new offer always ends the previous contract.
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A, fixed(9000, 2000)]);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        assert_eq!(src.engine.contract(), None);
        assert_eq!(src.last().data()[0] >> 28, 1);
        src.engine.detach();
        assert_eq!(src.engine.state(), State::Detached);
        assert!(src.engine.take_events() & event::DETACHED != 0);
        assert!(src.engine.capabilities().is_empty());
    }

    #[test]
    fn rejected_first_request_falls_back_to_5v() {
        let mut src = Source::new(9000, REV30);
        src.engine.request(9000, 0);
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A, fixed(9000, 2000)]);
        assert_eq!(src.last().data()[0] >> 28, 2);
        src.send(control::REJECT, &[]);
        assert_eq!(src.last().data()[0] >> 28, 1);
        src.send(control::ACCEPT, &[]);
        src.send(control::PS_RDY, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 5000);
        // With a contract, Wait keeps it and retries after SinkRequestTimer.
        src.engine.request(9000, 0);
        src.advance(1);
        src.send(control::WAIT, &[]);
        assert_eq!(src.engine.contract().unwrap().mv, 5000);
        let count = src.sent.len();
        src.advance(SINK_REQUEST_MS - 1);
        assert_eq!(src.sent.len(), count);
        src.advance(1);
        assert_eq!(src.last().data()[0] >> 28, 2);
    }

    #[test]
    fn lost_goodcrc_soft_resets_then_hard_resets() {
        let mut src = Source::new(5000, REV30);
        src.lose = 1;
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        assert!(src.last().is_control(control::SOFT_RESET));
        assert_eq!(src.last().id(), 0);
        assert_eq!(src.engine.state(), State::WaitCapabilities);
        let mut src = Source::new(5000, REV30);
        src.lose = 2;
        src.send(data::SOURCE_CAPABILITIES, &[FIXED_5V_3A]);
        assert_eq!(src.hard_resets, 1);
    }

    #[test]
    fn timers_survive_counter_wrap() {
        let mut src = Source::new(5000, REV30);
        src.now = u32::MAX - 5;
        src.engine.attach(src.now);
        src.advance(SINK_WAIT_CAP_MS - 1);
        assert_eq!(src.hard_resets, 0);
        src.advance(1);
        assert_eq!(src.hard_resets, 1);
        assert!(due(5, 10) && !due(10, 5) && due(u32::MAX, 3));
    }
}
