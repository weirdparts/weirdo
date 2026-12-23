//! Application handle for the USB-MIDI function.
use super::{CLASS_WAKER, UsbError, with_state};
use core::{future::poll_fn, task::Poll};

/// Received bulk packet not yet consumed by the application.
pub(super) struct Rx {
    buffer: [u8; 64],
    start: u8,
    end: u8,
    taken: bool,
}
impl Rx {
    pub const fn new() -> Self {
        Self {
            buffer: [0; 64],
            start: 0,
            end: 0,
            taken: false,
        }
    }
}

/// Owned handle for the MIDI function: one embedded input and one embedded
/// output jack on cable 0. Data moves as 4-byte USB-MIDI 1.0 event packets:
/// cable number and code index in byte 0, then the MIDI message bytes.
pub struct Midi {
    _private: (),
}
impl Midi {
    /// The MIDI function, once per boot, if the device started with MIDI.
    pub fn take() -> Option<Self> {
        with_state(|s| {
            if s.dev.midi.is_none() || s.midi.taken {
                return None;
            }
            s.midi.taken = true;
            Some(Self { _private: () })
        })
        .flatten()
    }
    /// Whether a host has configured the device.
    pub fn ready(&self) -> bool {
        with_state(|s| s.dev.configured()).unwrap_or(false)
    }
    /// Queue one event packet. `InvalidState` before a host configures the
    /// device; `WouldBlock` while the previous packet awaits the host.
    pub fn try_send(&mut self, packet: [u8; 4]) -> Result<(), UsbError> {
        with_state(|s| {
            if !s.dev.configured() {
                return Err(UsbError::InvalidState);
            }
            let midi = s.dev.midi.as_mut().ok_or(UsbError::Unsupported)?;
            midi.send_bytes(packet).map(|_| ())
        })
        .unwrap_or(Err(UsbError::InvalidState))
    }
    /// Queue a packet, waiting while the previous one is pending.
    pub async fn send(&mut self, packet: [u8; 4]) -> Result<(), UsbError> {
        poll_fn(|cx| {
            CLASS_WAKER.register(cx.waker());
            match self.try_send(packet) {
                Err(UsbError::WouldBlock) => Poll::Pending,
                result => Poll::Ready(result),
            }
        })
        .await
    }
    /// The next received event packet, if any. Incomplete trailing bytes of a
    /// bulk transfer are discarded.
    pub fn try_receive(&mut self) -> Option<[u8; 4]> {
        with_state(|s| {
            let rx = &mut s.midi;
            if rx.end - rx.start < 4 {
                let midi = s.dev.midi.as_mut()?;
                let len = midi.read(&mut rx.buffer).ok()?;
                rx.start = 0;
                rx.end = len as u8 & !3;
                if rx.end == 0 {
                    return None;
                }
            }
            let at = usize::from(rx.start);
            rx.start += 4;
            let mut packet = [0; 4];
            packet.copy_from_slice(&rx.buffer[at..at + 4]);
            Some(packet)
        })
        .flatten()
    }
    /// Wait for the next received event packet.
    pub async fn receive(&mut self) -> [u8; 4] {
        poll_fn(|cx| {
            CLASS_WAKER.register(cx.waker());
            match self.try_receive() {
                Some(packet) => Poll::Ready(packet),
                None => Poll::Pending,
            }
        })
        .await
    }
}
