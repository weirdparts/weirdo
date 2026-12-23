//! MAC0, the processor's 10/100 Ethernet controller, over RMII.
//!
//! The handle comes from a `mac0` core in the project's fabric, which puts the
//! RMII lines and MDIO on pins. The controller moves frames between the wire
//! and memory itself, through rings of descriptors in a [`Buffers`] the
//! program provides: [`Mac::send`] copies a frame into the next free transmit
//! buffer, and [`Mac::receive`] copies the oldest received frame out.

use core::ptr::{read_volatile, write_volatile};

const AHB_ENABLE: *mut u32 = 0x0300_0070 as *mut u32;
const AHB_MAC0: u32 = 1 << 3;
const BASE: usize = 0x4104_0000;
const CTRL: *mut u32 = BASE as *mut u32;
const STAT: *mut u32 = (BASE + 0x04) as *mut u32;
const MAC_MSB: *mut u32 = (BASE + 0x08) as *mut u32;
const MAC_LSB: *mut u32 = (BASE + 0x0c) as *mut u32;
const MDIO: *mut u32 = (BASE + 0x10) as *mut u32;
const TX_BASE: *mut u32 = (BASE + 0x14) as *mut u32;
const RX_BASE: *mut u32 = (BASE + 0x18) as *mut u32;

const CTRL_TX_EN: u32 = 1;
const CTRL_RX_EN: u32 = 1 << 1;
const CTRL_FULL_DUPLEX: u32 = 1 << 4;
const CTRL_PROMISCUOUS: u32 = 1 << 5;
const CTRL_RESET: u32 = 1 << 6;
const CTRL_100M: u32 = 1 << 7;
const CTRL_RMII: u32 = 1 << 16;
const STAT_ALL: u32 = 0x1ff;

const MDIO_WRITE: u32 = 1;
const MDIO_READ: u32 = 1 << 1;
const MDIO_BUSY: u32 = 1 << 3;

const DESC_LENGTH: u32 = 0x7ff;
const DESC_EN: u32 = 1 << 11;
const DESC_WRAP: u32 = 1 << 12;
/// Receive descriptor error bits: alignment, too long, CRC, overrun, length.
const DESC_RX_ERRORS: u32 = 0x1f << 14;

const SPINS: u32 = 2_000_000;

/// The longest frame, without its CRC, that a buffer holds.
pub const MAX_FRAME: usize = 1536;
const FRAME_WORDS: usize = MAX_FRAME / 4;
/// Descriptors in a ring; each ring takes one 256-byte table.
const RING: usize = 32;

/// `(GPIO port, bit)` of every lane the `mac0` core uses.
const LANES: [(usize, u32); 11] = [
    (7, 5),
    (7, 6),
    (7, 7),
    (8, 0),
    (8, 4),
    (8, 5),
    (9, 1),
    (9, 2),
    (9, 5),
    (9, 7),
    (4, 0),
];

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Descriptor {
    control: u32,
    address: u32,
}

/// Descriptor rings and frame buffers for `TX` transmit and `RX` receive
/// frames (1 to 32 each), at a 256-byte boundary as the controller needs.
#[repr(C, align(256))]
pub struct Buffers<const TX: usize, const RX: usize> {
    tx_ring: [Descriptor; RING],
    rx_ring: [Descriptor; RING],
    tx: [[u32; FRAME_WORDS]; TX],
    rx: [[u32; FRAME_WORDS]; RX],
}

impl<const TX: usize, const RX: usize> Buffers<TX, RX> {
    const VALID: () = assert!(TX >= 1 && TX <= RING && RX >= 1 && RX <= RING);

    /// Empty rings and buffers; put them in a `static`.
    pub const fn new() -> Self {
        let () = Self::VALID;
        Self {
            tx_ring: [Descriptor {
                control: 0,
                address: 0,
            }; RING],
            rx_ring: [Descriptor {
                control: 0,
                address: 0,
            }; RING],
            tx: [[0; FRAME_WORDS]; TX],
            rx: [[0; FRAME_WORDS]; RX],
        }
    }
}

impl<const TX: usize, const RX: usize> Default for Buffers<TX, RX> {
    fn default() -> Self {
        Self::new()
    }
}

/// Why a frame was not sent or received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Longer than [`MAX_FRAME`], or than the buffer given.
    Length,
    /// Every transmit buffer is still waiting to go out, or [`Mac::start`]
    /// has not been called.
    Busy,
    /// The controller marked the received frame bad (bits 14 to 18 of its
    /// descriptor).
    Frame(u32),
    /// The PHY did not answer in time.
    Timeout,
}

/// Link settings for [`Mac::start`]: what the PHY negotiated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// 100 Mbit/s rather than 10.
    pub speed_100: bool,
    /// Full duplex rather than half.
    pub full_duplex: bool,
}

/// Where the rings and buffers [`Mac::start`] was given live.
struct Rings {
    tx_ring: *mut Descriptor,
    rx_ring: *mut Descriptor,
    tx: *mut [u32; FRAME_WORDS],
    rx: *mut [u32; FRAME_WORDS],
    tx_count: usize,
    rx_count: usize,
}

/// MAC0.
pub struct Mac {
    rings: Option<Rings>,
    next_tx: usize,
    next_rx: usize,
    mdc: u32,
}

// SAFETY: the registers and rings are owned through this handle.
unsafe impl Send for Mac {}

impl Mac {
    /// # Safety
    /// The loaded fabric image must contain a `mac0` core, and no other handle
    /// to MAC0 may exist. `clock_hz` is the system clock.
    pub unsafe fn new(clock_hz: u32) -> Self {
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(AHB_ENABLE, read_volatile(AHB_ENABLE) | AHB_MAC0);
            for lane in LANES {
                crate::uart::peripheral_lane(lane);
            }
            write_volatile(CTRL, CTRL_RESET);
            for _ in 0..SPINS {
                if read_volatile(CTRL) & CTRL_RESET == 0 {
                    break;
                }
            }
        }
        // MDC at most 2.5 MHz: the clock divided by 16, 32, 64 or 128.
        let mdc = match clock_hz {
            0..=40_000_000 => 3,
            40_000_001..=80_000_000 => 2,
            80_000_001..=160_000_000 => 1,
            _ => 0,
        };
        Self {
            rings: None,
            next_tx: 0,
            next_rx: 0,
            mdc,
        }
    }

    fn mdio_wait(&self) -> Result<u32, Error> {
        for _ in 0..SPINS {
            // SAFETY: the MDIO register, owned through this handle.
            let value = unsafe { read_volatile(MDIO) };
            if value & MDIO_BUSY == 0 {
                return Ok(value);
            }
        }
        Err(Error::Timeout)
    }

    fn mdio(&mut self, phy: u8, register: u8, command: u32) -> Result<u32, Error> {
        self.mdio_wait()?;
        let value =
            command | self.mdc << 4 | (u32::from(register) & 31) << 6 | (u32::from(phy) & 31) << 11;
        // SAFETY: as above.
        unsafe { write_volatile(MDIO, value) };
        self.mdio_wait()
    }

    /// Read register `register` of the PHY at address `phy`.
    pub fn mdio_read(&mut self, phy: u8, register: u8) -> Result<u16, Error> {
        Ok((self.mdio(phy, register, MDIO_READ)? >> 16) as u16)
    }

    /// Write register `register` of the PHY at address `phy`.
    pub fn mdio_write(&mut self, phy: u8, register: u8, value: u16) -> Result<(), Error> {
        self.mdio(phy, register, MDIO_WRITE | u32::from(value) << 16)
            .map(drop)
    }

    /// The wrap bits of descriptor `index` of a ring of `used` descriptors at
    /// `ring`: the last one sends the controller back to the table's start.
    fn wrap(ring: *mut Descriptor, index: usize, used: usize) -> u32 {
        if index + 1 == used {
            ((ring as u32 >> 8) & 0x1f) << 27 | DESC_WRAP
        } else {
            0
        }
    }

    /// Start sending and receiving as `address`, through `buffers`. With
    /// `promiscuous` every frame is received, not only those for `address`
    /// and broadcast.
    pub fn start<const TX: usize, const RX: usize>(
        &mut self,
        address: [u8; 6],
        link: Link,
        promiscuous: bool,
        buffers: &'static mut Buffers<TX, RX>,
    ) {
        let rings = Rings {
            tx_ring: buffers.tx_ring.as_mut_ptr(),
            rx_ring: buffers.rx_ring.as_mut_ptr(),
            tx: buffers.tx.as_mut_ptr(),
            rx: buffers.rx.as_mut_ptr(),
            tx_count: TX,
            rx_count: RX,
        };
        // SAFETY: the rings live for the rest of the program and are only
        // reached through this handle and the controller.
        unsafe {
            for index in 0..RX {
                let descriptor = rings.rx_ring.add(index);
                write_volatile(&raw mut (*descriptor).address, rings.rx.add(index) as u32);
                write_volatile(
                    &raw mut (*descriptor).control,
                    DESC_EN | Self::wrap(rings.rx_ring, index, RX),
                );
            }
            for index in 0..TX {
                write_volatile(&raw mut (*rings.tx_ring.add(index)).control, 0);
            }
        }
        let control = CTRL_RMII
            | if link.speed_100 { CTRL_100M } else { 0 }
            | if link.full_duplex {
                CTRL_FULL_DUPLEX
            } else {
                0
            }
            | if promiscuous { CTRL_PROMISCUOUS } else { 0 };
        // SAFETY: MAC0's registers, owned through this handle.
        unsafe {
            write_volatile(STAT, STAT_ALL);
            write_volatile(MAC_MSB, u32::from(address[0]) << 8 | u32::from(address[1]));
            write_volatile(
                MAC_LSB,
                u32::from_be_bytes([address[2], address[3], address[4], address[5]]),
            );
            write_volatile(TX_BASE, rings.tx_ring as u32);
            write_volatile(RX_BASE, rings.rx_ring as u32);
            write_volatile(CTRL, control | CTRL_RX_EN);
        }
        self.rings = Some(rings);
        self.next_tx = 0;
        self.next_rx = 0;
    }

    /// Queue `frame` (destination, source, type and payload, without the
    /// CRC, which the controller adds) and return. Short frames are padded.
    pub fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        let rings = self.rings.as_ref().ok_or(Error::Busy)?;
        if frame.len() > MAX_FRAME {
            return Err(Error::Length);
        }
        let index = self.next_tx;
        // SAFETY: in bounds of the rings `start` was given; the controller
        // only reads a descriptor while its enable bit is set.
        unsafe {
            let descriptor = rings.tx_ring.add(index);
            if read_volatile(&raw const (*descriptor).control) & DESC_EN != 0 {
                return Err(Error::Busy);
            }
            let words = &mut *rings.tx.add(index);
            let length = frame.len().max(60);
            for (word, chunk) in words.iter_mut().zip(frame.chunks(4)) {
                let mut bytes = [0u8; 4];
                bytes[..chunk.len()].copy_from_slice(chunk);
                *word = u32::from_le_bytes(bytes);
            }
            for word in &mut words[frame.len().div_ceil(4)..length.div_ceil(4)] {
                *word = 0;
            }
            write_volatile(&raw mut (*descriptor).address, words.as_ptr() as u32);
            write_volatile(
                &raw mut (*descriptor).control,
                length as u32 | DESC_EN | Self::wrap(rings.tx_ring, index, rings.tx_count),
            );
            write_volatile(CTRL, read_volatile(CTRL) | CTRL_TX_EN);
        }
        self.next_tx = (index + 1) % rings.tx_count;
        Ok(())
    }

    /// Copy the oldest received frame into `out` and return its length, or
    /// `None` if none has arrived.
    pub fn receive(&mut self, out: &mut [u8]) -> Option<Result<usize, Error>> {
        let rings = self.rings.as_ref()?;
        let index = self.next_rx;
        // SAFETY: as in `send`; the controller clears the enable bit when a
        // frame has landed in the buffer.
        let result = unsafe {
            let descriptor = rings.rx_ring.add(index);
            let control = read_volatile(&raw const (*descriptor).control);
            if control & DESC_EN != 0 {
                return None;
            }
            let length = (control & DESC_LENGTH) as usize;
            let result = if control & DESC_RX_ERRORS != 0 {
                Err(Error::Frame(control & DESC_RX_ERRORS))
            } else if length > out.len() {
                Err(Error::Length)
            } else {
                let words = &*rings.rx.add(index);
                for (bytes, word) in out[..length].chunks_mut(4).zip(words) {
                    bytes.copy_from_slice(&word.to_le_bytes()[..bytes.len()]);
                }
                Ok(length)
            };
            write_volatile(
                &raw mut (*descriptor).control,
                DESC_EN | Self::wrap(rings.rx_ring, index, rings.rx_count),
            );
            write_volatile(CTRL, read_volatile(CTRL) | CTRL_RX_EN);
            result
        };
        self.next_rx = (index + 1) % rings.rx_count;
        Some(result)
    }

    /// The status register: bit 0 receive error, 1 transmit error, 2 frame
    /// received, 3 frame sent, 4 and 5 bus errors; cleared by this read.
    pub fn take_status(&mut self) -> u32 {
        // SAFETY: MAC0's status register, owned through this handle.
        unsafe {
            let status = read_volatile(STAT);
            write_volatile(STAT, status & STAT_ALL);
            status
        }
    }
}
