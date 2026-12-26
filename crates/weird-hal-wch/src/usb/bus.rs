//! X035 USBFS device controller. EP4 shares EP0's DMA area, so this driver
//! never offers it. `Bus<4>` exposes EP0 and the single-direction EP1–EP3
//! used by the CDC console; `Bus<7>` adds single-direction EP5–EP7 for
//! composite devices. Each endpoint owns one 64-byte DMA buffer.
use crate::pac::{
    self,
    usb::vals::{EpRxResponse as Rx, EpTxResponse as Tx, UsbToken},
};
use core::{
    cell::{RefCell, UnsafeCell},
    sync::atomic::{Ordering, compiler_fence},
};
use critical_section::Mutex;
use usb_device::{
    Result, UsbDirection, UsbError,
    bus::{PollResult, UsbBus},
    endpoint::{EndpointAddress, EndpointType},
};

#[repr(C, align(4))]
pub(super) struct Dma(UnsafeCell<[u8; 64]>);
impl Dma {
    pub const fn new() -> Self {
        Self(UnsafeCell::new([0; 64]))
    }
    fn address(&self) -> usize {
        self.0.get() as usize
    }
    pub(super) fn write(&self, data: &[u8]) {
        // CPU writes only while this endpoint NAKs IN. DMA storage never moves.
        for (i, byte) in data.iter().enumerate() {
            unsafe {
                self.0.get().cast::<u8>().add(i).write_volatile(*byte);
            }
        }
        compiler_fence(Ordering::Release);
        #[cfg(target_arch = "riscv32")]
        qingke::riscv::asm::fence();
    }
    pub(super) fn read(&self, data: &mut [u8]) {
        #[cfg(target_arch = "riscv32")]
        qingke::riscv::asm::fence();
        compiler_fence(Ordering::Acquire);
        // TRANSFER/INT_BUSY holds the received packet until poll clears it.
        for (i, byte) in data.iter_mut().enumerate() {
            *byte = unsafe { self.0.get().cast::<u8>().add(i).read_volatile() };
        }
    }
}

#[derive(Clone, Copy)]
struct Ep {
    input: bool,
    output: bool,
    max_packet: u16,
    pending: Option<usize>,
    setup: bool,
    busy: bool,
    packet: [u8; 64],
}
impl Default for Ep {
    fn default() -> Self {
        Self {
            input: false,
            output: false,
            max_packet: 0,
            pending: None,
            setup: false,
            busy: false,
            packet: [0; 64],
        }
    }
}
struct State<const N: usize> {
    dma: &'static mut [Dma; N],
    ep: [Ep; N],
    /// Slot of the console's notification endpoint. usbd-serial allocates it
    /// first, then the one for its input and the one for its output.
    console: usize,
    suspended: bool,
}
/// Endpoint number of a driver slot. EP4 is skipped: it shares EP0's DMA.
#[inline(always)]
const fn endpoint(slot: usize) -> usize {
    if slot < 4 { slot } else { slot + 1 }
}
/// Driver slot of an endpoint number, if this bus offers it.
#[inline(always)]
fn slot<const N: usize>(endpoint: usize) -> Option<usize> {
    match endpoint {
        0..=3 => Some(endpoint),
        5..=7 if N == 7 => Some(endpoint - 1),
        _ => None,
    }
}
// Endpoint numbers come from `endpoint()`: 0..=3 or 5..=7. The clamps keep
// the PAC's index assertions provably true, so they compile away.
#[inline(always)]
fn ep_ctrl(endpoint: usize) -> pac::common::Reg<pac::usb::regs::UepCtrl, pac::common::RW> {
    if endpoint < 4 {
        regs().uep01234_ctrl(endpoint)
    } else {
        regs().uep567_ctrl(endpoint.saturating_sub(5).min(2))
    }
}
#[inline(always)]
fn ep_t_len(endpoint: usize) -> pac::common::Reg<pac::usb::regs::UepTLen, pac::common::RW> {
    if endpoint < 4 {
        regs().uep01234_t_len(endpoint)
    } else {
        regs().uep567_t_len(endpoint.saturating_sub(5).min(2))
    }
}
#[inline(always)]
fn ep_dma(endpoint: usize) -> pac::common::Reg<pac::usb::regs::UepDma, pac::common::RW> {
    if endpoint < 4 {
        regs().uep0123_dma(endpoint)
    } else {
        regs().uep567_dma(endpoint.saturating_sub(5).min(2))
    }
}
pub(super) struct Bus<const N: usize> {
    state: Mutex<RefCell<State<N>>>,
}
#[cfg(not(test))]
pub(super) fn regs() -> pac::usb::Usbd {
    // X035's PAC exposes shared and device views of the same USBFS block.
    unsafe { pac::usb::Usbd::from_ptr(pac::USBFS.as_ptr()) }
}
impl<const N: usize> Bus<N> {
    pub fn new(dma: &'static mut [Dma; N]) -> Self {
        const { assert!(N == 4 || N == 7) };
        #[cfg(not(test))]
        for b in dma.iter() {
            assert!((0x2000_0000..=0x2000_4fc0).contains(&b.address()));
        }
        Self {
            state: Mutex::new(RefCell::new(State {
                dma,
                ep: [Ep::default(); N],
                console: 0,
                suspended: false,
            })),
        }
    }
    #[inline(always)]
    fn with<R>(&self, f: impl FnOnce(&mut State<N>) -> R) -> R {
        critical_section::with(|cs| f(&mut self.state.borrow(cs).borrow_mut()))
    }
}
impl<const N: usize> UsbBus for Bus<N> {
    fn alloc_ep(
        &mut self,
        dir: UsbDirection,
        address: Option<EndpointAddress>,
        kind: EndpointType,
        size: u16,
        _: u8,
    ) -> Result<EndpointAddress> {
        if size == 0 || size > 64 || matches!(kind, EndpointType::Isochronous { .. }) {
            return Err(UsbError::Unsupported);
        }
        self.with(|s| {
            let index = if let Some(a) = address {
                if a.direction() != dir {
                    return Err(UsbError::InvalidEndpoint);
                }
                slot::<N>(a.index()).ok_or(UsbError::InvalidEndpoint)?
            } else if kind == EndpointType::Control {
                0
            } else {
                (1..N)
                    .find(|&i| !s.ep[i].input && !s.ep[i].output)
                    .ok_or(UsbError::EndpointOverflow)?
            };
            if (index == 0) != (kind == EndpointType::Control) {
                return Err(UsbError::InvalidEndpoint);
            }
            let ep = &mut s.ep[index];
            if (index != 0 && (ep.input || ep.output))
                || (dir == UsbDirection::In && ep.input)
                || (dir == UsbDirection::Out && ep.output)
            {
                return Err(UsbError::InvalidEndpoint);
            }
            if dir == UsbDirection::In {
                ep.input = true;
            } else {
                ep.output = true;
            }
            ep.max_packet = size;
            if s.console == 0 && kind == EndpointType::Interrupt {
                s.console = index;
            }
            Ok(EndpointAddress::from_parts(endpoint(index), dir))
        })
    }
    fn enable(&mut self) {
        regs().ctrl().write(|w| {
            w.set_reset_sie(true);
            w.set_clr_all(true);
        });
        for _ in 0..100 {
            core::hint::spin_loop();
        }
        regs().ctrl().write(|w| {
            w.set_dma_en(true);
            w.set_int_busy(true);
        });
        self.reset();
        regs().int_en().write(|w| {
            w.set_bus_rst(true);
            w.set_transfer(true);
            w.set_suspend(true);
        });
        regs().udev_ctrl().write(|w| {
            w.set_pd_dis(true);
            w.set_port_en(true);
        });
        regs().ctrl().modify(|w| w.set_dev_pu_en(true));
    }
    fn reset(&self) {
        self.with(|s| {
            regs().dev_ad().write(|w| w.set_mask_usb_addr(0));
            regs().uep4_1_mod().write(|_| {});
            regs().uep2_3_mod().write(|_| {});
            regs().uep567_mod().write(|_| {});
            regs().uepx_mod().write(|_| {});
            for (i, ep) in s.ep.iter_mut().enumerate() {
                let n = endpoint(i);
                ep.pending = None;
                ep.setup = false;
                ep.busy = false;
                ep_dma(n)
                    .write(|w| w.set_buf_addr(s.dma[i].address().wrapping_sub(0x2000_0000) as u16));
                ep_t_len(n).write(|w| w.set_t_len(0));
                ep_ctrl(n).write(|w| {
                    w.set_t_res(Tx::NAK);
                    w.set_r_res(if ep.output { Rx::ACK } else { Rx::NAK });
                });
                match n {
                    1 => regs().uep4_1_mod().modify(|w| {
                        w.set_tx_en(1, ep.input);
                        w.set_rx_en(1, ep.output);
                    }),
                    2 => regs().uep2_3_mod().modify(|w| {
                        w.set_tx_en(0, ep.input);
                        w.set_rx_en(0, ep.output);
                    }),
                    3 => regs().uep2_3_mod().modify(|w| {
                        w.set_tx_en(1, ep.input);
                        w.set_rx_en(1, ep.output);
                    }),
                    5..=7 if N == 7 => regs().uep567_mod().modify(|w| {
                        w.set_tx_en(n - 5, ep.input);
                        w.set_rx_en(n - 5, ep.output);
                    }),
                    _ => (),
                }
            }
            s.suspended = false;
            regs().int_fg().write(|w| {
                w.set_bus_rst(true);
                w.set_transfer(true);
                w.set_suspend(true);
            });
        });
    }
    fn set_device_address(&self, addr: u8) {
        regs().dev_ad().write(|w| w.set_mask_usb_addr(addr));
    }
    fn write(&self, address: EndpointAddress, data: &[u8]) -> Result<usize> {
        self.with(|s| {
            let n = address.index();
            let i = slot::<N>(n).ok_or(UsbError::InvalidEndpoint)?;
            let ep = &mut s.ep[i];
            if !address.is_in() || !ep.input {
                return Err(UsbError::InvalidEndpoint);
            }
            if data.len() > ep.max_packet as usize {
                return Err(UsbError::BufferOverflow);
            }
            if ep.busy {
                return Err(UsbError::WouldBlock);
            }
            s.dma[i].write(data);
            ep.busy = true;
            ep_t_len(n).write(|w| w.set_t_len(data.len() as u8));
            ep_ctrl(n).modify(|w| w.set_t_res(Tx::ACK));
            Ok(data.len())
        })
    }
    fn read(&self, address: EndpointAddress, data: &mut [u8]) -> Result<usize> {
        self.with(|s| {
            let n = address.index();
            let i = slot::<N>(n).ok_or(UsbError::InvalidEndpoint)?;
            let ep = &mut s.ep[i];
            if address.is_in() || !ep.output {
                return Err(UsbError::InvalidEndpoint);
            }
            let len = ep.pending.ok_or(UsbError::WouldBlock)?;
            if len > data.len() {
                return Err(UsbError::BufferOverflow);
            }
            data[..len].copy_from_slice(&ep.packet[..len]);
            ep.pending = None;
            ep.setup = false;
            ep_ctrl(n).modify(|w| w.set_r_res(Rx::ACK));
            Ok(len)
        })
    }
    fn set_stalled(&self, address: EndpointAddress, stalled: bool) {
        self.with(|s| {
            let n = address.index();
            let Some(i) = slot::<N>(n) else {
                return;
            };
            ep_ctrl(n).modify(|w| {
                if address.is_in() {
                    w.set_t_res(if stalled { Tx::STALL } else { Tx::NAK });
                    if !stalled && i != 0 {
                        w.set_t_tog(false);
                        s.ep[i].busy = false;
                    }
                } else {
                    w.set_r_res(if stalled {
                        Rx::STALL
                    } else if s.ep[i].pending.is_some() {
                        Rx::NAK
                    } else {
                        Rx::ACK
                    });
                    // usb-device unstalls EP0 after every SETUP. SETUP already
                    // selected DATA1; CLEAR_FEATURE resets only non-control PIDs.
                    if !stalled && i != 0 {
                        w.set_r_tog(false);
                    }
                }
            });
        });
    }
    fn is_stalled(&self, address: EndpointAddress) -> bool {
        if slot::<N>(address.index()).is_none() {
            return false;
        }
        let c = ep_ctrl(address.index()).read();
        if address.is_in() {
            c.t_res() == Tx::STALL
        } else {
            c.r_res() == Rx::STALL
        }
    }
    fn suspend(&self) {} // Keep the clock on for USB resume and software recovery.
    fn resume(&self) {}
    fn poll(&self) -> PollResult {
        self.with(|s| {
            let flags = regs().int_fg().read();
            if flags.bus_rst() {
                return PollResult::Reset;
            }
            let mut complete = 0;
            if flags.transfer() {
                let status = regs().int_st().read();
                let n = if status.mask_token() == UsbToken::SETUP {
                    0
                } else {
                    status.mask_uis_endp() as usize
                };
                if let Some(i) = slot::<N>(n) {
                    let ep = &mut s.ep[i];
                    match status.mask_token() {
                        UsbToken::SETUP => {
                            ep.busy = false;
                            ep.setup = true;
                            ep.pending = Some(8);
                            s.dma[0].read(&mut ep.packet[..8]);
                            regs().uep01234_ctrl(0).write(|w| {
                                w.set_t_res(Tx::NAK);
                                w.set_r_res(Rx::NAK);
                                w.set_t_tog(true);
                                w.set_r_tog(true);
                            });
                        }
                        UsbToken::OUT if status.tog_ok() => {
                            let len = regs().rx_len().read().rx_len() as usize;
                            ep_ctrl(n).modify(|w| {
                                w.set_r_res(Rx::NAK);
                                w.set_r_tog(!w.r_tog());
                            });
                            if len <= ep.max_packet as usize && ep.pending.is_none() {
                                s.dma[i].read(&mut ep.packet[..len]);
                                if i == s.console + 1 && tools::request(&ep.packet[..len]) {
                                    ep_ctrl(n).modify(|w| w.set_r_res(Rx::ACK));
                                } else {
                                    ep.pending = Some(len);
                                }
                            } else {
                                ep_ctrl(n).modify(|w| w.set_r_res(Rx::STALL));
                            }
                        }
                        UsbToken::IN => {
                            ep.busy = false;
                            ep_ctrl(n).modify(|w| {
                                w.set_t_res(Tx::NAK);
                                w.set_t_tog(!w.t_tog());
                            });
                            complete |= 1 << n;
                        }
                        _ => (), // Duplicate OUT packets do not advance the DATA PID.
                    }
                }
                regs().int_fg().write(|w| w.set_transfer(true));
                let i = (s.console + 2).min(N - 1);
                if !s.ep[i].busy {
                    let length = tools::reply(&s.dma[i]);
                    if length != 0 {
                        s.ep[i].busy = true;
                        ep_t_len(endpoint(i)).write(|w| w.set_t_len(length as u8));
                        ep_ctrl(endpoint(i)).modify(|w| w.set_t_res(Tx::ACK));
                    }
                }
            }
            let mut out = 0;
            let mut setup = 0;
            for (i, ep) in s.ep.iter().enumerate() {
                if ep.pending.is_some() {
                    if ep.setup {
                        setup |= 1 << endpoint(i);
                    } else {
                        out |= 1 << endpoint(i);
                    }
                }
            }
            if out | setup | complete != 0 {
                return PollResult::Data {
                    ep_out: out,
                    ep_setup: setup,
                    ep_in_complete: complete,
                };
            }
            if flags.suspend() {
                regs().int_fg().write(|w| w.set_suspend(true));
                s.suspended = regs().mis_st().read().suspend();
                return if s.suspended {
                    PollResult::Suspend
                } else {
                    PollResult::Resume
                };
            }
            PollResult::None
        })
    }
}

/// The IDE's tools in the program. They answer its requests on the console, and
/// the program does not see those. The linker sets the two functions in a build
/// with tools, see `weird_board_config::ch32::CAPTURE_SYMBOLS`.
#[cfg(target_arch = "riscv32")]
mod tools {
    use super::Dma;

    macro_rules! linked {
        ($name:literal) => {{
            let address: usize;
            // SAFETY: loads an address, which is 0 if the linker has none.
            unsafe {
                core::arch::asm!(
                    concat!(".weak ", $name),
                    concat!("lui {0}, %hi(", $name, ")"),
                    concat!("addi {0}, {0}, %lo(", $name, ")"),
                    out(reg) address,
                    options(pure, nomem, nostack),
                )
            };
            address
        }};
    }

    /// Whether `packet` was for the tools.
    #[inline(always)]
    pub fn request(packet: &[u8]) -> bool {
        let address = linked!("__usb_request");
        // SAFETY: the linker sets it to a function with this signature.
        address != 0
            && unsafe {
                let ask: unsafe extern "C" fn(*const u8, usize) -> bool =
                    core::mem::transmute(address);
                ask(packet.as_ptr(), packet.len())
            }
    }

    /// Move a waiting answer to `buffer` and return its length, or 0.
    #[inline(always)]
    pub fn reply(buffer: &Dma) -> usize {
        let address = linked!("__usb_reply");
        if address == 0 {
            return 0;
        }
        // SAFETY: as above. The endpoint is idle.
        let length = unsafe {
            let take: unsafe extern "C" fn(*mut u8) -> usize = core::mem::transmute(address);
            take(buffer.0.get().cast())
        };
        qingke::riscv::asm::fence();
        length
    }
}
/// Answers requests for `T` with their own text.
#[cfg(not(target_arch = "riscv32"))]
mod tools {
    use super::Dma;
    use std::{sync::Mutex, vec::Vec};

    static REPLY: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    pub fn request(packet: &[u8]) -> bool {
        let ours = packet.starts_with(b"\x1b_T");
        if ours {
            *REPLY.lock().unwrap() = packet.to_vec();
        }
        ours
    }
    pub fn reply(buffer: &Dma) -> usize {
        let reply = core::mem::take(&mut *REPLY.lock().unwrap());
        buffer.write(&reply);
        reply.len()
    }
}

// Host tests use the actual PAC register layout in RAM. They inject controller
// events explicitly; this does not simulate USB electrical timing or DMA races.
#[cfg(test)]
static mut TEST_REGISTERS: [u32; 32] = [0; 32];
#[cfg(test)]
fn regs() -> pac::usb::Usbd {
    unsafe { pac::usb::Usbd::from_ptr(core::ptr::addr_of_mut!(TEST_REGISTERS).cast()) }
}
/// Controller event injection shared by the bus and descriptor tests. The
/// register file is one static, so each test holds `lock()` throughout.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    pub(crate) use pac::usb::vals::UsbToken;
    use std::{sync::Mutex, vec::Vec};

    static LOCK: Mutex<()> = Mutex::new(());
    pub(crate) fn lock() -> std::sync::MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn event(token: UsbToken, ep: u8, toggle_ok: bool, len: u16) {
        let raw = regs().as_ptr().cast::<u8>();
        // Model hardware writes to read-only registers. W1C effects are injected
        // on the next event rather than pretending ordinary RAM implements them.
        unsafe {
            raw.add(6).write_volatile(2);
            raw.add(7)
                .write_volatile((token.to_bits() << 4) | ep | if toggle_ok { 0x40 } else { 0 });
            raw.add(8).cast::<u16>().write_volatile(len);
        }
    }
    pub(crate) fn no_event() {
        regs().int_fg().write_value(pac::usb::regs::UsbIntFg(0));
    }
    pub(crate) fn tx_len(endpoint: usize) -> usize {
        ep_t_len(endpoint).read().t_len() as usize
    }
    pub(crate) fn tx_armed(endpoint: usize) -> bool {
        ep_ctrl(endpoint).read().t_res() == Tx::ACK
    }
    pub(crate) fn uep567_mod() -> u8 {
        regs().uep567_mod().read().0
    }
    pub(crate) fn dma_offset(endpoint: usize) -> u16 {
        ep_dma(endpoint).read().buf_addr()
    }
    /// Run a control transfer through `poll`: SETUP, an optional OUT data
    /// stage, then IN packets until a short one and the status stage.
    /// Returns the IN data, or None if the device stalled the request.
    pub(crate) fn control(
        ep0: *const Dma,
        poll: &mut dyn FnMut(),
        setup: [u8; 8],
        out: &[u8],
    ) -> Option<Vec<u8>> {
        // SAFETY: the test owns the leaked DMA array; the bus only touches it
        // inside poll, which runs on this thread.
        let ep0 = unsafe { &*ep0 };
        ep0.write(&setup);
        event(UsbToken::SETUP, 0, true, 8);
        poll();
        if setup[0] & 0x80 == 0 {
            if !out.is_empty() {
                ep0.write(out);
                event(UsbToken::OUT, 0, true, out.len() as u16);
                poll();
            }
            if !tx_armed(0) {
                return None;
            }
            event(UsbToken::IN, 0, true, 0);
            poll();
            return Some(Vec::new());
        }
        let mut data = Vec::new();
        loop {
            if !tx_armed(0) {
                return None;
            }
            let len = tx_len(0);
            let mut packet = [0; 64];
            ep0.read(&mut packet[..len]);
            data.extend_from_slice(&packet[..len]);
            event(UsbToken::IN, 0, true, 0);
            poll();
            if len < 64 {
                break;
            }
        }
        event(UsbToken::OUT, 0, true, 0);
        poll();
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{control, event, lock, no_event, tx_len};
    use super::*;
    use std::boxed::Box;
    use usb_device::{
        bus::UsbBusAllocator,
        device::{UsbDeviceBuilder, UsbVidPid},
    };
    use usbd_serial::SerialPort;

    #[test]
    fn controller_packets_and_upstream_cdc_control_transfers() {
        let _registers = lock();
        let dma = Box::leak(Box::new([const { Dma::new() }; 4]));
        let raw = dma.as_ptr();
        let mut bus = Bus::new(dma);
        let ep0out = bus
            .alloc_ep(UsbDirection::Out, None, EndpointType::Control, 64, 0)
            .unwrap();
        bus.alloc_ep(UsbDirection::In, None, EndpointType::Control, 64, 0)
            .unwrap();
        let out = bus
            .alloc_ep(UsbDirection::Out, None, EndpointType::Bulk, 64, 0)
            .unwrap();
        let input = bus
            .alloc_ep(UsbDirection::In, None, EndpointType::Bulk, 64, 0)
            .unwrap();
        bus.alloc_ep(UsbDirection::In, None, EndpointType::Interrupt, 8, 1)
            .unwrap();
        assert!(
            bus.alloc_ep(UsbDirection::In, None, EndpointType::Bulk, 64, 0)
                .is_err()
        );
        assert!(
            bus.alloc_ep(
                UsbDirection::Out,
                Some(EndpointAddress::from(4)),
                EndpointType::Bulk,
                64,
                0
            )
            .is_err()
        );
        bus.enable();
        no_event();
        // A duplicate OUT must not advance DATA PID or become readable.
        unsafe {
            (*raw.add(out.index())).write(b"abc");
        }
        event(UsbToken::OUT, out.index() as u8, false, 3);
        assert!(matches!(bus.poll(), PollResult::None));
        assert!(!regs().uep01234_ctrl(out.index()).read().r_tog());
        assert!(matches!(
            bus.read(out, &mut [0; 64]),
            Err(UsbError::WouldBlock)
        ));
        event(UsbToken::OUT, out.index() as u8, true, 3);
        assert!(matches!(bus.poll(), PollResult::Data { ep_out: 2, .. }));
        assert!(matches!(
            bus.read(out, &mut [0; 2]),
            Err(UsbError::BufferOverflow)
        ));
        assert!(regs().uep01234_ctrl(out.index()).read().r_res() == Rx::NAK);
        let mut received = [0; 64];
        assert_eq!(bus.read(out, &mut received).unwrap(), 3);
        assert_eq!(&received[..3], b"abc");
        assert!(regs().uep01234_ctrl(out.index()).read().r_res() == Rx::ACK);
        assert!(matches!(
            bus.write(input, &[0; 65]),
            Err(UsbError::BufferOverflow)
        ));
        assert_eq!(bus.write(input, b"hello").unwrap(), 5);
        assert!(matches!(
            bus.write(input, b"busy"),
            Err(UsbError::WouldBlock)
        ));
        event(UsbToken::IN, input.index() as u8, true, 0);
        assert!(matches!(
            bus.poll(),
            PollResult::Data {
                ep_in_complete: 4,
                ..
            }
        ));
        assert!(regs().uep01234_ctrl(input.index()).read().t_tog());
        bus.set_stalled(input, true);
        assert!(bus.is_stalled(input));
        bus.set_stalled(input, false);
        assert!(!bus.is_stalled(input));
        assert!(!regs().uep01234_ctrl(input.index()).read().t_tog());
        // A new SETUP preempts an unread control transfer and starts DATA1.
        unsafe {
            (*raw).write(&[0; 8]);
        }
        event(UsbToken::SETUP, 0, true, 8);
        bus.poll();
        assert_eq!(bus.read(ep0out, &mut received).unwrap(), 8);
        assert!(regs().uep01234_ctrl(0).read().t_tog());
        bus.reset();
        no_event();
        assert!(matches!(
            bus.read(out, &mut received),
            Err(UsbError::WouldBlock)
        ));
        assert!(!regs().uep01234_ctrl(out.index()).read().r_tog());

        // Exercise the real upstream device/class stacks against this driver.
        let dma = Box::leak(Box::new([const { Dma::new() }; 4]));
        let raw = dma.as_ptr();
        let alloc = UsbBusAllocator::new(Bus::new(dma));
        let mut serial = usbd_serial::SerialPort::new(&alloc);
        let mut device = UsbDeviceBuilder::new(&alloc, UsbVidPid(0x1209, 1))
            .max_packet_size_0(64)
            .unwrap()
            .build();
        no_event();
        // SET_ADDRESS only takes effect after the status IN is acknowledged.
        unsafe {
            (*raw).write(&[0, 5, 7, 0, 0, 0, 0, 0]);
        }
        event(UsbToken::SETUP, 0, true, 8);
        device.poll(&mut [&mut serial]);
        assert_eq!(regs().dev_ad().read().mask_usb_addr(), 0);
        event(UsbToken::IN, 0, true, 0);
        device.poll(&mut [&mut serial]);
        assert_eq!(regs().dev_ad().read().mask_usb_addr(), 7);
        unsafe {
            (*raw).write(&[0, 9, 1, 0, 0, 0, 0, 0]);
        }
        event(UsbToken::SETUP, 0, true, 8);
        device.poll(&mut [&mut serial]);
        event(UsbToken::IN, 0, true, 0);
        device.poll(&mut [&mut serial]);
        // A multi-packet configuration descriptor uses alternating IN PIDs,
        // then a DATA1 zero-length OUT status stage.
        unsafe {
            (*raw).write(&[0x80, 6, 0, 2, 0, 0, 255, 0]);
        }
        event(UsbToken::SETUP, 0, true, 8);
        device.poll(&mut [&mut serial]);
        assert_eq!(regs().uep01234_t_len(0).read().t_len(), 64);
        assert!(regs().uep01234_ctrl(0).read().r_tog());
        assert!(regs().uep01234_ctrl(0).read().t_tog());
        event(UsbToken::IN, 0, true, 0);
        device.poll(&mut [&mut serial]);
        let last_len = regs().uep01234_t_len(0).read().t_len();
        assert!(last_len > 0 && last_len < 64);
        assert!(!regs().uep01234_ctrl(0).read().t_tog());
        event(UsbToken::IN, 0, true, 0);
        device.poll(&mut [&mut serial]);
        event(UsbToken::OUT, 0, true, 0);
        device.poll(&mut [&mut serial]);
        // CDC SET_LINE_CODING with a seven-byte OUT data stage.
        unsafe {
            (*raw).write(&[0x21, 0x20, 0, 0, 0, 0, 7, 0]);
        }
        event(UsbToken::SETUP, 0, true, 8);
        device.poll(&mut [&mut serial]);
        assert!(regs().uep01234_ctrl(0).read().r_tog());
        unsafe {
            (*raw).write(&[0xb0, 4, 0, 0, 0, 0, 8]);
        }
        event(UsbToken::OUT, 0, true, 7);
        device.poll(&mut [&mut serial]);
        assert_eq!(serial.line_coding().data_rate(), 1200);
        assert!(regs().uep01234_ctrl(0).read().t_res() == Tx::ACK);
        assert_eq!(regs().uep01234_t_len(0).read().t_len(), 0);
        event(UsbToken::IN, 0, true, 0);
        device.poll(&mut [&mut serial]);
        assert!(regs().uep01234_ctrl(0).read().t_res() == Tx::NAK);
        // Fill the upstream stream buffer and the controller's pending packet.
        // Reading in the application must release backpressure without another
        // OUT interrupt or losing a full-sized packet.
        for value in 0..3 {
            assert!(regs().uep01234_ctrl(2).read().r_res() == Rx::ACK);
            unsafe {
                (*raw.add(2)).write(&[value; 64]);
            }
            event(UsbToken::OUT, 2, true, 64);
            device.poll(&mut [&mut serial]);
            if value < 2 {
                // Poll into SerialPort's internal buffer without consuming it.
                // Its public read method, not UsbClass::poll, drains the bus.
                assert_eq!(serial.read(&mut []).unwrap(), 0);
            }
        }
        assert!(regs().uep01234_ctrl(2).read().r_res() == Rx::NAK);
        for value in 0..3 {
            let mut packet = [0; 64];
            assert_eq!(serial.read(&mut packet).unwrap(), 64);
            assert_eq!(packet, [value; 64]);
        }
        assert!(regs().uep01234_ctrl(2).read().r_res() == Rx::ACK);
        assert_eq!(serial.write(&[0x5a; 64]).unwrap(), 64);
        let mut transmitted = [0; 64];
        unsafe {
            (*raw.add(3)).read(&mut transmitted);
        }
        assert_eq!(transmitted, [0x5a; 64]);
        event(UsbToken::IN, 3, true, 0);
        device.poll(&mut [&mut serial]);
        // usbd-serial terminates the full-sized transfer with a ZLP.
        assert_eq!(regs().uep01234_t_len(3).read().t_len(), 0);
        assert!(regs().uep01234_ctrl(3).read().t_res() == Tx::ACK);
        event(UsbToken::IN, 3, true, 0);
        device.poll(&mut [&mut serial]);
        assert!(serial.flush().is_ok());
        // USB reset clears application endpoint state and permits enumeration again.
        regs().int_fg().write_value(pac::usb::regs::UsbIntFg(1));
        device.poll(&mut [&mut serial]);
        assert_eq!(regs().dev_ad().read().mask_usb_addr(), 0);
    }

    #[test]
    fn tools_answer_before_the_program_reads() {
        let _registers = lock();
        let dma = Box::leak(Box::new([const { Dma::new() }; 4]));
        let raw = dma.as_ptr();
        let alloc = Box::leak(Box::new(UsbBusAllocator::new(Bus::new(dma))));
        let mut serial = SerialPort::new(alloc);
        let mut device = UsbDeviceBuilder::new(alloc, UsbVidPid(0x1209, 1)).build();
        let mut poll = |serial: &mut SerialPort<'static, _>| {
            device.poll(&mut [serial]);
        };
        no_event();
        for setup in [[0, 5, 7, 0, 0, 0, 0, 0], [0, 9, 1, 0, 0, 0, 0, 0]] {
            control(raw, &mut || poll(&mut serial), setup, &[]).unwrap();
        }
        // SAFETY: the bus reads and writes this memory only in `poll`.
        let received = |bytes: &[u8]| {
            unsafe { (*raw.add(2)).write(bytes) };
            event(UsbToken::OUT, 2, true, bytes.len() as u16);
        };
        let sent = |bytes: &mut [u8]| unsafe { (*raw.add(3)).read(bytes) };

        // The program's output is under way, so the answer waits for its end.
        serial.write(b"text").unwrap();
        received(b"\x1b_Tq\x1b\\");
        poll(&mut serial);
        assert_eq!(tx_len(3), 4);
        assert!(regs().uep01234_ctrl(2).read().r_res() == Rx::ACK);
        serial.write(b"more").unwrap();
        let mut answer = [0; 6];
        event(UsbToken::IN, 3, true, 0);
        poll(&mut serial);
        sent(&mut answer);
        assert_eq!((tx_len(3), &answer), (6, b"\x1b_Tq\x1b\\"));
        event(UsbToken::IN, 3, true, 0);
        poll(&mut serial);
        let mut text = [0; 4];
        sent(&mut text);
        assert_eq!((tx_len(3), &text), (4, b"more"));
        // The program reads only what was typed.
        received(b"typed");
        poll(&mut serial);
        let mut read = [0; 64];
        assert_eq!(serial.read(&mut read), Ok(5));
        assert_eq!(&read[..5], b"typed");
    }

    #[test]
    fn composite_bus_offers_ep5_to_ep7_but_never_ep4() {
        let _registers = lock();
        let dma = Box::leak(Box::new([const { Dma::new() }; 7]));
        let raw = dma.as_ptr();
        let mut bus = Bus::new(dma);
        bus.alloc_ep(UsbDirection::Out, None, EndpointType::Control, 64, 0)
            .unwrap();
        bus.alloc_ep(UsbDirection::In, None, EndpointType::Control, 64, 0)
            .unwrap();
        assert!(
            bus.alloc_ep(
                UsbDirection::In,
                Some(EndpointAddress::from(0x84)),
                EndpointType::Interrupt,
                8,
                1
            )
            .is_err()
        );
        let dirs = [
            UsbDirection::Out,
            UsbDirection::In,
            UsbDirection::In,
            UsbDirection::Out,
            UsbDirection::In,
            UsbDirection::In,
        ];
        let addresses: std::vec::Vec<_> = dirs
            .iter()
            .map(|&d| {
                bus.alloc_ep(d, None, EndpointType::Bulk, 64, 0)
                    .unwrap()
                    .index()
            })
            .collect();
        assert_eq!(addresses, [1, 2, 3, 5, 6, 7]);
        assert!(
            bus.alloc_ep(UsbDirection::In, None, EndpointType::Bulk, 64, 0)
                .is_err()
        );
        bus.enable();
        no_event();
        // EP5 receives, EP6 and EP7 transmit; each has its own DMA buffer.
        assert_eq!(fixture::uep567_mod(), 0x02 | 0x04 | 0x10);
        let offsets: std::vec::Vec<_> = [5, 6, 7].map(fixture::dma_offset).into();
        assert!(offsets.iter().all(|&o| o != 0) && offsets[0] != offsets[1]);
        let ep5 = EndpointAddress::from_parts(5, UsbDirection::Out);
        let ep7 = EndpointAddress::from_parts(7, UsbDirection::In);
        unsafe {
            (*raw.add(4)).write(b"midi");
        }
        event(UsbToken::OUT, 5, true, 4);
        assert!(matches!(bus.poll(), PollResult::Data { ep_out: 0x20, .. }));
        let mut received = [0; 64];
        assert_eq!(bus.read(ep5, &mut received).unwrap(), 4);
        assert_eq!(&received[..4], b"midi");
        assert_eq!(bus.write(ep7, &[4, 1, 2]).unwrap(), 3);
        assert!(fixture::tx_armed(7) && fixture::tx_len(7) == 3);
        let mut transmitted = [0; 3];
        unsafe {
            (*raw.add(6)).read(&mut transmitted);
        }
        assert_eq!(transmitted, [4, 1, 2]);
        event(UsbToken::IN, 7, true, 0);
        assert!(matches!(
            bus.poll(),
            PollResult::Data {
                ep_in_complete: 0x80,
                ..
            }
        ));
        assert!(!fixture::tx_armed(7));
        bus.set_stalled(ep7, true);
        assert!(bus.is_stalled(ep7));
        // EP4 tokens are ignored rather than aliasing another slot.
        event(UsbToken::IN, 4, true, 0);
        assert!(matches!(bus.poll(), PollResult::None));
    }
}
