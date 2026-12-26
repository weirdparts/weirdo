//! USB device: a serial port (CDC ACM) on the chip's own USB pins.
//!
//! The controller needs a 60 MHz clock from the fabric's PLL, so the handle
//! comes from a `usb0` core in the project's fabric. Diretta USB applications
//! service the controller in the USB0 interrupt. The loader and direct SWD
//! projects call [`UsbSerial::poll`] every few milliseconds instead.

use crate::{capture, irq};
use core::ptr::{addr_of_mut, read_volatile, write_volatile};

const AHB_ENABLE: *mut u32 = 0x0300_0070 as *mut u32;
const AHB_USB0: u32 = 1 << 1;

const BASE: usize = 0x4100_1000;
const USBCMD: *mut u32 = (BASE + 0x140) as *mut u32;
const USBSTS: *mut u32 = (BASE + 0x144) as *mut u32;
const USBINTR: *mut u32 = (BASE + 0x148) as *mut u32;
const FRINDEX: *const u32 = (BASE + 0x14c) as *const u32;
const DEVICEADDR: *mut u32 = (BASE + 0x154) as *mut u32;
const ENDPOINTLISTADDR: *mut u32 = (BASE + 0x158) as *mut u32;
const USBMODE: *mut u32 = (BASE + 0x1a8) as *mut u32;
const ENDPTSETUPSTAT: *mut u32 = (BASE + 0x1ac) as *mut u32;
const ENDPTPRIME: *mut u32 = (BASE + 0x1b0) as *mut u32;
const ENDPTFLUSH: *mut u32 = (BASE + 0x1b4) as *mut u32;
const ENDPTCOMPLETE: *mut u32 = (BASE + 0x1bc) as *mut u32;
const ENDPTCTRL: *mut u32 = (BASE + 0x1c0) as *mut u32;

const CMD_RUN: u32 = 1;
const CMD_RESET: u32 = 1 << 1;
const CMD_SETUP_TRIPWIRE: u32 = 1 << 13;
const STS_USB: u32 = 1; // SETUP or transfer completion
const STS_RESET: u32 = 1 << 6;
/// Device mode, with setup lockouts off (the tripwire is used instead).
const MODE_DEVICE: u32 = 0b1010;
const TOKEN_ACTIVE: u32 = 1 << 7;
/// Report the transfer in ENDPTCOMPLETE when it finishes.
const TOKEN_COMPLETE: u32 = 1 << 15;
const TERMINATE: u32 = 1;
/// A transfer ends when its bytes are done, with no extra empty packet.
const HEAD_EXACT: u32 = 1 << 29;
const SPINS: u32 = 100_000;

/// Endpoint 0 and the bulk endpoints carry at most this many bytes a packet.
const PACKET: usize = 64;
const NOTIFY: usize = 1;
const DATA: usize = 2;

/// A queue head: the controller's state for one direction of one endpoint.
#[repr(C)]
#[derive(Clone, Copy)]
struct QueueHead {
    capabilities: u32,
    current: u32,
    next: u32,
    token: u32,
    buffers: [u32; 5],
    reserved: u32,
    setup: [u32; 2],
    padding: [u32; 4],
}

/// The controller reads the queue heads at an address aligned to 2 KiB.
#[repr(C, align(2048))]
struct QueueHeads([QueueHead; 8]);

/// A transfer descriptor: one buffer handed to the controller.
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Transfer {
    next: u32,
    token: u32,
    buffers: [u32; 5],
    reserved: u32,
}

#[repr(C, align(4))]
struct Buffer([u8; PACKET]);

const CONTROL_BYTES: usize = 128;
#[repr(C, align(4))]
struct ControlBuffer([u8; CONTROL_BYTES]);

const EMPTY_HEAD: QueueHead = QueueHead {
    capabilities: 0,
    current: 0,
    next: TERMINATE,
    token: 0,
    buffers: [0; 5],
    reserved: 0,
    setup: [0; 2],
    padding: [0; 4],
};
const ZERO_HEAD: QueueHead = QueueHead {
    next: 0,
    ..EMPTY_HEAD
};
const ZERO_TRANSFER: Transfer = Transfer {
    next: 0,
    token: 0,
    buffers: [0; 5],
    reserved: 0,
};

// All zero, so none of this is stored in the image; `new` fills the heads in.
static mut HEADS: QueueHeads = QueueHeads([ZERO_HEAD; 8]);
static mut TRANSFERS: [Transfer; 8] = [ZERO_TRANSFER; 8];
/// Endpoint 0 data. The controller reads its buffers itself and cannot read
/// flash, so every reply is copied here first.
static mut CONTROL: ControlBuffer = ControlBuffer([0; CONTROL_BYTES]);
static mut RECEIVE: Buffer = Buffer([0; PACKET]);
static mut TRANSMIT: Buffer = Buffer([0; PACKET]);

/// Diretta and Diretta Boot share 16d0:1601 and use distinct product names.
#[rustfmt::skip]
const DEVICE: [u8; 18] = [
    18, 1, 0x00, 0x02, 2, 0, 0, PACKET as u8,
    0xd0, 0x16, 0x01, 0x16, 0x00, 0x01, 1, 2, 0, 1,
];
#[rustfmt::skip]
const CONFIGURATION: [u8; 67] = [
    9, 2, 67, 0, 2, 1, 0, 0x80, 50, // configuration: two interfaces, bus powered, 100 mA
    9, 4, 0, 0, 1, 2, 2, 0, 0, // communications interface, abstract control model
    5, 0x24, 0, 0x10, 0x01, // header
    5, 0x24, 1, 0, 1, // call management
    4, 0x24, 2, 2, // abstract control: line coding and control line state
    5, 0x24, 6, 0, 1, // union of interfaces 0 and 1
    7, 5, 0x80 | NOTIFY as u8, 3, 8, 0, 16, // notification endpoint, interrupt IN
    9, 4, 1, 0, 2, 0x0a, 0, 0, 0, // data interface
    7, 5, DATA as u8, 2, PACKET as u8, 0, 0, // bulk OUT
    7, 5, 0x80 | DATA as u8, 2, PACKET as u8, 0, 0, // bulk IN
];
const LANGUAGES: [u8; 4] = [4, 3, 0x09, 0x04];
const MANUFACTURER: &[u8] = b"weird.parts";
// Direct SWD programs do not opt into Diretta’s 1200-baud reset.
const PRODUCT: &[u8] = b"AG32 USB";

const DEFAULT_CODING: [u8; 7] = [0x00, 0xc2, 0x01, 0x00, 0, 0, 8]; // 115200 8N1

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Idle,
    LineCodingOut,
    ResetAfterStatus,
}

fn touch_1200(enabled: bool, was_open: bool, opened: bool, coding: &[u8; 7]) -> bool {
    enabled && was_open && !opened && coding[..4] == 1200u32.to_le_bytes()
}

/// USB product name that advertises support for 1200-baud recovery.
pub const APP_PRODUCT: &str = "Diretta";

/// A USB serial port. The host sees a CDC ACM device.
pub struct UsbSerial {
    _private: (),
}

/// Takes a request and writes its answer, whose size it returns.
type Answer = unsafe fn(&[u8], &mut [u8]) -> usize;

// The handle can move or go out of scope while USB0 still needs to answer
// the host. Keep the state at a fixed address alongside the DMA buffers.
struct State {
    product: &'static [u8],
    configured: bool,
    /// The host opened the port (it raised DTR).
    opened: bool,
    line_coding: [u8; 7],
    control: Control,
    loader_reset: bool,
    /// Bytes of the last received packet not yet read, and where they start.
    received: usize,
    taken: usize,
    receiving: bool,
    transmitting: bool,
    /// Answers the IDE's requests for recorded signals.
    capture: Option<Answer>,
    /// Answers the IDE's debugger, in a debug build.
    debugger: Option<Answer>,
    /// Bytes of a request in the receive buffer that has no answer yet.
    asked: usize,
}

impl State {
    const fn new() -> Self {
        Self {
            product: PRODUCT,
            configured: false,
            opened: false,
            line_coding: DEFAULT_CODING,
            control: Control::Idle,
            loader_reset: false,
            received: 0,
            taken: 0,
            receiving: false,
            transmitting: false,
            capture: None,
            debugger: None,
            asked: 0,
        }
    }
}

static mut STATE: State = State::new();

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    // SAFETY: single hart. Only the unique handle, the USB0 handler and the
    // debugger access STATE, with interrupts masked. No callback re-enters here.
    irq::critical(|| unsafe { f(&mut *addr_of_mut!(STATE)) })
}

#[cfg(target_arch = "riscv32")]
pub(crate) fn set_debugger(answer: Answer) {
    with_state(|state| state.debugger = Some(answer));
}

#[cfg(target_arch = "riscv32")]
pub(crate) fn is_configured() -> bool {
    with_state(|state| state.configured)
}

/// Serve the bus for a stopped program. Returns whether the port is open.
#[cfg(target_arch = "riscv32")]
pub(crate) fn service() -> bool {
    with_state(|state| {
        state.poll();
        state.configured && state.opened
    })
}

fn usb_interrupt() {
    with_state(State::poll);
}

fn wait_clear(register: *mut u32, mask: u32) {
    for _ in 0..SPINS {
        // SAFETY: a readable USB controller register.
        if unsafe { read_volatile(register) } & mask == 0 {
            return;
        }
    }
}

/// Hand `length` bytes at `buffer` to the controller on one endpoint direction.
///
/// # Safety
/// The buffer must stay valid, and untouched by the program, until the
/// transfer completes or is flushed.
unsafe fn prime(endpoint: usize, to_host: bool, buffer: *mut u8, length: usize) {
    let index = endpoint * 2 + usize::from(to_host);
    // SAFETY: the statics are only touched from the single `UsbSerial` handle;
    // the controller owns an entry between prime and completion.
    unsafe {
        let transfer = addr_of_mut!(TRANSFERS[index]);
        let address = buffer as u32;
        (*transfer).next = TERMINATE;
        (*transfer).token = (length as u32) << 16 | TOKEN_COMPLETE | TOKEN_ACTIVE;
        // A transfer may cross into the next 4 KiB page.
        (*transfer).buffers = [address, (address & !0xfff) + 0x1000, 0, 0, 0];
        let head = addr_of_mut!(HEADS.0[index]);
        (*head).next = transfer as u32;
        (*head).token = 0;
        write_volatile(ENDPTPRIME, 1 << (endpoint + if to_host { 16 } else { 0 }));
    }
}

/// What [`UsbSerial::with_capture`] does.
///
/// # Safety
/// As [`UsbSerial::with_capture`].
#[doc(hidden)]
pub unsafe fn answer_captures() {
    with_state(|state| state.capture = Some(capture::answer_from_circuit));
}

impl UsbSerial {
    /// Start the controller and attach to the bus.
    ///
    /// # Safety
    /// The loaded fabric image must supply the USB clock, and no other handle
    /// may exist. Detach any prior instance before reusing the controller.
    pub unsafe fn new() -> Self {
        // SAFETY: fixed registers and the driver's own statics, owned through
        // this handle.
        unsafe {
            write_volatile(AHB_ENABLE, read_volatile(AHB_ENABLE) | AHB_USB0);
            write_volatile(USBCMD, CMD_RESET);
            wait_clear(USBCMD, CMD_RESET);
            write_volatile(USBMODE, read_volatile(USBMODE) | MODE_DEVICE);
            Self::reset_endpoint_zero();
            write_volatile(ENDPOINTLISTADDR, addr_of_mut!(HEADS) as u32);
            // Run with no interrupt threshold delay; attaching raises D+.
            write_volatile(USBCMD, CMD_RUN);
        }
        with_state(|state| *state = State::new());
        Self { _private: () }
    }

    unsafe fn reset_endpoint_zero() {
        // SAFETY: the controller is stopped or has just been flushed.
        unsafe {
            let heads = addr_of_mut!(HEADS.0);
            for index in 0..8 {
                (*heads)[index] = EMPTY_HEAD;
                (*heads)[index].capabilities = HEAD_EXACT | (PACKET as u32) << 16;
            }
            // Report a received SETUP on the OUT side.
            (*heads)[0].capabilities |= 1 << 15;
        }
    }

    /// Enable Diretta's USB upload shortcut. The generated board enables it
    /// only for applications using the resident loader. Closing an open
    /// port at 1200 baud requests recovery on the next software reset.
    ///
    /// # Safety
    /// The linker must reserve the 16 bytes above the Diretta USB stack
    /// for the first stage. Direct SWD applications use that space.
    /// The application must also leave the USB0 interrupt to this driver.
    pub unsafe fn with_loader_reset(self) -> Self {
        with_state(|state| {
            state.loader_reset = true;
            state.product = APP_PRODUCT.as_bytes();
        });
        // SAFETY: the caller reserves USB0. Install the handler before
        // unmasking reset, SETUP and transfer completion events.
        unsafe {
            irq::Interrupt::new(irq::USB0).enable(usb_interrupt);
            write_volatile(USBINTR, STS_RESET | STS_USB);
        }
        #[cfg(target_arch = "riscv32")]
        {
            unsafe extern "C" {
                /// `ag32_return`, or the debugger's in a debug build.
                fn __debug_ready();
            }
            // SAFETY: either function only waits.
            unsafe { __debug_ready() };
        }
        self
    }

    /// Let the IDE record the signals of `[fabric.capture]`. The driver answers
    /// its requests, so the program never reads them.
    ///
    /// # Safety
    /// The loaded circuit must have cores with registers on the processor's bus.
    pub unsafe fn with_capture(self) -> Self {
        // SAFETY: forwarded to the caller.
        unsafe { answer_captures() };
        self
    }

    /// Set the USB product string before polling. The descriptor holds 16 ASCII bytes.
    pub fn set_product(&mut self, name: &'static str) {
        with_state(|state| state.product = name.as_bytes());
    }

    /// Whether the host has configured the device.
    pub fn is_configured(&self) -> bool {
        with_state(|state| state.configured)
    }

    /// The number of the last start-of-frame from the host, 0 to 2047. The
    /// host sends one every millisecond while the device is configured; see
    /// [`crate::fcb::OscillatorTrim`].
    pub fn frame(&self) -> u16 {
        // SAFETY: a read-only controller register.
        (unsafe { read_volatile(FRINDEX) } >> 3 & 0x7ff) as u16
    }

    /// Whether a program on the host has the port open.
    pub fn is_open(&self) -> bool {
        with_state(|state| state.configured && state.opened)
    }

    /// Service the bus: resets, control requests and finished transfers.
    pub fn poll(&mut self) {
        with_state(State::poll);
    }
}

impl State {
    // The SRAM linker places the USB service above the diagnostic mailbox,
    // leaving the small low code region available for the application.
    #[cfg_attr(target_arch = "riscv32", unsafe(link_section = ".usb_service"))]
    #[inline(never)]
    fn poll(&mut self) {
        // SAFETY: USB controller registers and the driver's statics, owned
        // through this handle.
        unsafe {
            let status = read_volatile(USBSTS);
            write_volatile(USBSTS, status);
            if status & STS_RESET != 0 {
                write_volatile(ENDPTSETUPSTAT, read_volatile(ENDPTSETUPSTAT));
                write_volatile(ENDPTCOMPLETE, read_volatile(ENDPTCOMPLETE));
                wait_clear(ENDPTPRIME, u32::MAX);
                write_volatile(ENDPTFLUSH, u32::MAX);
                wait_clear(ENDPTFLUSH, u32::MAX);
                write_volatile(DEVICEADDR, 0);
                UsbSerial::reset_endpoint_zero();
                self.control = Control::Idle;
                self.line_coding = DEFAULT_CODING;
                self.configured = false;
                self.opened = false;
                self.receiving = false;
                self.transmitting = false;
                self.received = 0;
                self.taken = 0;
                self.asked = 0;
            }
            // Consume the previous control transfer before a new SETUP can
            // reuse its descriptor and buffer. Only accept all seven bytes.
            let complete = read_volatile(ENDPTCOMPLETE);
            write_volatile(ENDPTCOMPLETE, complete);
            match self.control {
                Control::LineCodingOut if complete & 1 != 0 => {
                    self.control = Control::Idle;
                    let token = read_volatile(addr_of_mut!(TRANSFERS[0].token));
                    if token & 0x7fff_00ff == 0 {
                        self.line_coding = read_volatile(addr_of_mut!(CONTROL.0).cast::<[u8; 7]>());
                        self.reply(&[], 0);
                    } else {
                        Self::stall();
                    }
                }
                Control::ResetAfterStatus if complete & (1 << 16) != 0 => {
                    self.control = Control::Idle;
                    if read_volatile(addr_of_mut!(TRANSFERS[1].token)) & 0xff == 0 {
                        // The host has received the DTR acknowledgement.
                        write_volatile(USBCMD, 0);
                        crate::system::reset_to_usb_loader();
                    }
                }
                _ => {}
            }
            if read_volatile(ENDPTSETUPSTAT) & 1 != 0 {
                write_volatile(ENDPTSETUPSTAT, 1);
                // Read the packet again if another SETUP arrived meanwhile.
                let setup = loop {
                    write_volatile(USBCMD, read_volatile(USBCMD) | CMD_SETUP_TRIPWIRE);
                    let setup = read_volatile(addr_of_mut!(HEADS.0[0].setup));
                    if read_volatile(USBCMD) & CMD_SETUP_TRIPWIRE != 0 {
                        break setup;
                    }
                };
                write_volatile(USBCMD, read_volatile(USBCMD) & !CMD_SETUP_TRIPWIRE);
                // A new request cancels whatever endpoint 0 was doing.
                write_volatile(ENDPTFLUSH, 0x0001_0001);
                wait_clear(ENDPTFLUSH, 0x0001_0001);
                write_volatile(ENDPTCOMPLETE, 0x0001_0001);
                self.control = Control::Idle;
                self.setup(setup);
            }
            if complete & 1 << DATA != 0 {
                let left = (read_volatile(addr_of_mut!(TRANSFERS[DATA * 2].token)) >> 16) & 0x7fff;
                self.received = PACKET - left as usize;
                self.taken = 0;
                self.receiving = false;
                let packet = &(&(*addr_of_mut!(RECEIVE.0)))[..self.received];
                if self.answers(packet).is_some() {
                    self.asked = self.received;
                    self.received = 0;
                }
            }
            if complete & 1 << (16 + DATA) != 0 {
                self.transmitting = false;
            }
            // The answer waits for the program's own packet to go out.
            let request = &(&(*addr_of_mut!(RECEIVE.0)))[..self.asked];
            if !self.transmitting
                && let Some(answer) = self.answers(request)
            {
                let reply = &mut (&mut (*addr_of_mut!(TRANSMIT.0)))[..PACKET - 1];
                let length = answer(request, reply);
                self.asked = 0;
                self.transmitting = true;
                prime(DATA, true, addr_of_mut!(TRANSMIT.0).cast(), length);
            }
            if self.configured && !self.receiving && self.asked == 0 && self.taken == self.received
            {
                self.received = 0;
                self.taken = 0;
                self.receiving = true;
                prime(DATA, false, addr_of_mut!(RECEIVE.0).cast(), PACKET);
            }
        }
    }

    /// Who answers a packet instead of the program.
    #[inline(always)] // Part of `poll`, outside of the small code region.
    fn answers(&self, packet: &[u8]) -> Option<Answer> {
        match weird_link::request(packet)? {
            b'W' => self.capture,
            b'D' => self.debugger,
            _ => None,
        }
    }

    /// Answer a control request with `data`, or with nothing.
    #[cfg_attr(target_arch = "riscv32", unsafe(link_section = ".usb_service"))]
    #[inline(never)]
    unsafe fn reply(&mut self, data: &[u8], asked: usize) {
        let length = data.len().min(asked).min(CONTROL_BYTES);
        // SAFETY: endpoint 0 was flushed before the request was handled, so
        // the controller is not using the control buffer.
        unsafe {
            let buffer = addr_of_mut!(CONTROL.0);
            (&mut (*buffer))[..length].copy_from_slice(&data[..length]);
            prime(0, true, buffer.cast(), length);
            if length != 0 {
                // The host acknowledges with an empty packet.
                prime(0, false, addr_of_mut!(RECEIVE.0).cast(), 0);
            }
        }
    }

    unsafe fn stall() {
        // SAFETY: endpoint 0's control register; the stall clears on the next SETUP.
        unsafe { write_volatile(ENDPTCTRL, read_volatile(ENDPTCTRL) | 1 << 16 | 1) };
    }

    unsafe fn setup(&mut self, setup: [u32; 2]) {
        let kind = setup[0] as u8;
        let request = (setup[0] >> 8) as u8;
        let value = (setup[0] >> 16) as u16;
        let length = (setup[1] >> 16) as usize;
        let comm = self.configured && setup[1] as u16 == 0;
        // SAFETY: called from `poll` with endpoint 0 idle.
        unsafe {
            match (kind & 0x60, request) {
                // Standard requests.
                (0x00, 6) => match (value >> 8, value & 0xff) {
                    (1, _) => self.reply(&DEVICE, length),
                    (2, _) => self.reply(&CONFIGURATION, length),
                    (3, 0) => self.reply(&LANGUAGES, length),
                    (3, index @ (1 | 2)) => {
                        let text = if index == 1 {
                            MANUFACTURER
                        } else {
                            self.product
                        };
                        let mut descriptor = [0u8; 2 + 2 * 16];
                        let total = 2 + 2 * text.len().min(16);
                        descriptor[0] = total as u8;
                        descriptor[1] = 3;
                        for (position, byte) in text.iter().take(16).enumerate() {
                            descriptor[2 + 2 * position] = *byte;
                        }
                        self.reply(&descriptor[..total], length);
                    }
                    _ => Self::stall(),
                },
                (0x00, 5) => {
                    // Take the address once the status stage has gone out.
                    write_volatile(DEVICEADDR, u32::from(value) << 25 | 1 << 24);
                    self.reply(&[], 0);
                }
                (0x00, 9) => {
                    // Notification endpoint: interrupt IN. Data endpoint: bulk
                    // both ways. Enabled with their data toggles reset.
                    write_volatile(ENDPTCTRL.add(NOTIFY), (1 << 23) | (1 << 22) | (3 << 18));
                    write_volatile(
                        ENDPTCTRL.add(DATA),
                        (1 << 23) | (1 << 22) | (2 << 18) | (1 << 7) | (1 << 6) | (2 << 2),
                    );
                    self.configured = value != 0;
                    self.opened = false;
                    self.line_coding = DEFAULT_CODING;
                    self.reply(&[], 0);
                }
                (0x00, 8) => self.reply(&[u8::from(self.configured)], length),
                (0x00, 0) => self.reply(&[0, 0], length),
                (0x00, 1 | 3 | 11) => self.reply(&[], 0),
                // Class requests of the communications interface.
                (0x20, 0x20) if comm && kind == 0x21 && value == 0 && length == 7 => {
                    self.control = Control::LineCodingOut;
                    prime(0, false, addr_of_mut!(CONTROL.0).cast(), 7);
                }
                (0x20, 0x21) if comm && kind == 0xa1 && value == 0 => {
                    let coding = self.line_coding;
                    self.reply(&coding, length);
                }
                (0x20, 0x22) if comm && kind == 0x21 && length == 0 => {
                    let opened = value & 1 != 0;
                    if touch_1200(self.loader_reset, self.opened, opened, &self.line_coding) {
                        self.control = Control::ResetAfterStatus;
                    }
                    self.opened = opened;
                    self.reply(&[], 0);
                }
                _ => Self::stall(),
            }
        }
    }
}

impl UsbSerial {
    /// Copy received bytes into `buffer`; returns how many.
    pub fn read(&mut self, buffer: &mut [u8]) -> usize {
        with_state(|state| {
            state.poll();
            let count = (state.received - state.taken).min(buffer.len());
            // SAFETY: the controller is not using the receive buffer while
            // `receiving` is false, which holds whenever bytes are waiting.
            unsafe {
                let source = addr_of_mut!(RECEIVE.0);
                buffer[..count].copy_from_slice(&(&(*source))[state.taken..state.taken + count]);
            }
            state.taken += count;
            count
        })
    }

    /// One received byte, if any.
    pub fn read_byte(&mut self) -> Option<u8> {
        let mut byte = [0];
        (self.read(&mut byte) == 1).then_some(byte[0])
    }

    /// Queue up to one packet of `bytes` for the host; returns how many were
    /// taken. Returns 0 while the previous packet is still going out or the
    /// device is not configured.
    pub fn write(&mut self, bytes: &[u8]) -> usize {
        with_state(|state| {
            state.poll();
            if !state.configured || state.transmitting || bytes.is_empty() {
                return 0;
            }
            // One short of a full packet, so the host never waits for more.
            let count = bytes.len().min(PACKET - 1);
            // SAFETY: the controller is not using the transmit buffer while
            // `transmitting` is false.
            unsafe {
                let buffer = addr_of_mut!(TRANSMIT.0);
                (&mut (*buffer))[..count].copy_from_slice(&bytes[..count]);
                state.transmitting = true;
                prime(DATA, true, buffer.cast(), count);
            }
            count
        })
    }

    /// True when the host has taken the last queued packet.
    pub fn tx_idle(&mut self) -> bool {
        with_state(|state| {
            state.poll();
            !state.transmitting
        })
    }

    /// Detach and stop DMA before another image takes ownership of SRAM.
    /// Do not hand off memory if the controller failed to reset.
    pub fn detach(self) -> bool {
        // SAFETY: the handle owns this controller, whose clock is still running.
        unsafe {
            if with_state(|state| state.loader_reset) {
                irq::Interrupt::new(irq::USB0).disable();
                write_volatile(USBINTR, 0);
            }
            write_volatile(USBCMD, 0);
            write_volatile(USBCMD, CMD_RESET);
            wait_clear(USBCMD, CMD_RESET);
            read_volatile(USBCMD) & CMD_RESET == 0
        }
    }

    /// Send all of `bytes`, polling until the host has taken them. Gives up,
    /// dropping the rest, if the device is not configured or the host stops
    /// reading.
    pub fn write_all(&mut self, mut bytes: &[u8]) {
        let mut idle = 0u32;
        while !bytes.is_empty() && self.is_configured() && idle < 2_000_000 {
            let sent = self.write(bytes);
            bytes = &bytes[sent..];
            idle = if sent == 0 { idle + 1 } else { 0 };
        }
    }
}

impl core::fmt::Write for UsbSerial {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.write_all(text.as_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_falling_dtr_at_1200_requests_the_loader() {
        let mut coding = DEFAULT_CODING;
        for baud in [0u32, 1200, 1201, 9600, 115200, 1200 + 65536] {
            coding[..4].copy_from_slice(&baud.to_le_bytes());
            assert_eq!(touch_1200(true, true, false, &coding), baud == 1200);
            assert!(!touch_1200(false, true, false, &coding));
            assert!(!touch_1200(true, false, false, &coding));
            assert!(!touch_1200(true, false, true, &coding));
            assert!(!touch_1200(true, true, true, &coding));
        }
    }
}
