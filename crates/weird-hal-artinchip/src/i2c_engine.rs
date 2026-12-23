//! Register-level blocking I²C engine, also exercised with a host register model.
use embedded_hal::i2c::{ErrorKind, NoAcknowledgeSource, Operation};

pub(crate) const CMD: usize = 0x10;
pub(crate) const CLEAR: usize = 0x3c;
pub(crate) const RAW: usize = 0x40;
pub(crate) const ENABLE: usize = 0x48;
pub(crate) const ENABLED: usize = 0x4c;
pub(crate) const STATUS: usize = 0x50;
const ABORT_SOURCE: usize = 0x54;
const TX_LEVEL: usize = 0x98;
const RX_LEVEL: usize = 0x9c;
const STOP: u32 = 1 << 9;
const ABORT: u32 = 1 << 6;
const CLEAR_ALL: u32 = 0x6fe1;
const LIMIT: u64 = 400_000; // 100 ms at 4 MHz, whole transaction
const CLEANUP_LIMIT: u64 = 4_000; // 1 ms

/// Blocking D121 I²C errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Requested speed is neither standard 100 kHz nor fast 400 kHz.
    InvalidFrequency,
    /// Pins do not match a supported controller route.
    InvalidPins,
    /// Only seven-bit addresses are supported.
    InvalidAddress,
    /// Empty buffers are unsupported; no bus traffic was emitted.
    EmptyOperation,
    /// Controller revision is not the documented version 1.0.
    UnsupportedRevision,
    /// Address or data was not acknowledged.
    NoAcknowledge(NoAcknowledgeSource),
    /// Another controller won arbitration.
    ArbitrationLost,
    /// Hardware abort source, retained for diagnostics.
    Abort(u32),
    /// Unexpected receive FIFO underflow or SCL stuck indication.
    Bus,
    /// The transaction or controller state change exceeded its deadline.
    Timeout,
    /// Previous cleanup failed; this owner cannot be reused.
    Fault,
}
impl embedded_hal::i2c::Error for Error {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::NoAcknowledge(source) => ErrorKind::NoAcknowledge(*source),
            Self::ArbitrationLost => ErrorKind::ArbitrationLoss,
            Self::Bus => ErrorKind::Bus,
            _ => ErrorKind::Other,
        }
    }
}

pub(crate) trait Registers {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, value: u32);
    fn now(&mut self) -> u64;
}

pub(crate) struct Engine<R> {
    pub registers: R,
    faulted: bool,
    held_address: Option<u8>,
}
impl<R: Registers> Engine<R> {
    pub fn new(registers: R) -> Self {
        Self {
            registers,
            faulted: false,
            held_address: None,
        }
    }
    fn error(&mut self) -> Result<(), Error> {
        let raw = self.registers.read(RAW);
        if raw & ABORT != 0 {
            let source = self.registers.read(ABORT_SOURCE);
            return Err(if source & (1 << 12) != 0 {
                Error::ArbitrationLost
            } else if source & 1 != 0 {
                Error::NoAcknowledge(NoAcknowledgeSource::Address)
            } else if source & 8 != 0 {
                Error::NoAcknowledge(NoAcknowledgeSource::Data)
            } else {
                Error::Abort(source)
            });
        }
        if raw & ((1 << 14) | 1) != 0 {
            return Err(Error::Bus);
        }
        Ok(())
    }
    fn wait(&mut self, start: u64, predicate: impl Fn(&mut R) -> bool) -> Result<(), Error> {
        loop {
            self.error()?;
            if self.registers.now().wrapping_sub(start) >= LIMIT {
                return Err(Error::Timeout);
            }
            if predicate(&mut self.registers) {
                return Ok(());
            }
        }
    }
    /// Abort pending FIFO work, then wait for disable acknowledgement. Failure
    /// retains a sticky fault; no subsequent transaction can emit traffic.
    pub fn disable(&mut self) -> Result<(), Error> {
        self.held_address = None;
        if self.registers.read(ENABLED) & 1 != 0 && self.registers.read(STATUS) & 1 != 0 {
            self.registers.write(ENABLE, 3);
        }
        self.registers.write(ENABLE, 0);
        let start = self.registers.now();
        while self.registers.read(ENABLED) & 1 != 0 {
            if self.registers.now().wrapping_sub(start) >= CLEANUP_LIMIT {
                self.faulted = true;
                return Err(Error::Timeout);
            }
        }
        self.registers.write(CLEAR, CLEAR_ALL);
        Ok(())
    }
    pub fn transaction(&mut self, address: u8, ops: &mut [Operation<'_>]) -> Result<(), Error> {
        self.segment(address, ops, true)
    }
    /// Transfer a segment, optionally holding SCL for a subsequent repeated start.
    /// A held controller cannot change target address without first aborting it.
    pub fn segment(
        &mut self,
        address: u8,
        ops: &mut [Operation<'_>],
        stop: bool,
    ) -> Result<(), Error> {
        if self.faulted {
            return Err(Error::Fault);
        }
        if address > 0x7f {
            return Err(Error::InvalidAddress);
        }
        for op in ops.iter() {
            let empty = match op {
                Operation::Read(b) => b.is_empty(),
                Operation::Write(b) => b.is_empty(),
            };
            if empty {
                return Err(Error::EmptyOperation);
            }
        }
        if ops.is_empty() {
            return Ok(());
        }
        let restart = self.held_address.is_some();
        if self.held_address.is_some_and(|old| old != address) {
            self.disable()?;
            return Err(Error::InvalidAddress);
        }
        if !restart {
            self.disable()?;
            self.registers.write(0x04, u32::from(address));
            self.registers.write(ENABLE, 1);
        }
        let start = self.registers.now();
        self.registers.write(CLEAR, 1 << 13);
        let result = self.transfer(start, ops, stop, restart);
        if stop || result.is_err() {
            let cleanup = self.disable();
            result.and(cleanup)
        } else {
            self.held_address = Some(address);
            Ok(())
        }
    }
    fn transfer(
        &mut self,
        start: u64,
        ops: &mut [Operation<'_>],
        stop: bool,
        restart: bool,
    ) -> Result<(), Error> {
        self.wait(start, |r| r.read(ENABLED) & 1 != 0)?;
        let last = ops.len() - 1;
        let mut previous_read = None;
        for (index, op) in ops.iter_mut().enumerate() {
            let reading = matches!(op, Operation::Read(_));
            let length = match op {
                Operation::Read(b) => b.len(),
                Operation::Write(b) => b.len(),
            };
            for byte in 0..length {
                self.wait(start, |r| r.read(TX_LEVEL) < 8)?;
                let mut command = match op {
                    Operation::Read(_) => 1 << 8,
                    Operation::Write(b) => u32::from(b[byte]),
                };
                if byte == 0
                    && ((index == 0 && restart) || previous_read.is_some_and(|old| old != reading))
                {
                    command |= 1 << 10;
                }
                if stop && index == last && byte + 1 == length {
                    command |= STOP;
                }
                self.registers.write(CMD, command);
                if let Operation::Read(buffer) = op {
                    // One outstanding read prevents RX FIFO overflow even for
                    // slices larger than the eight-byte hardware FIFO.
                    self.wait(start, |r| r.read(RX_LEVEL) != 0)?;
                    buffer[byte] = self.registers.read(CMD) as u8;
                }
            }
            previous_read = Some(reading);
        }
        if !stop {
            // MASTER_ON_HOLD is asserted after the last byte/ACK, when the
            // controller stretches SCL waiting for more commands. TX empty alone
            // is insufficient. Documented by ArtInChip hal_i2c.h, bit 13.
            return self.wait(start, |r| {
                r.read(RAW) & ((1 << 13) | ABORT | 1 | (1 << 14)) == 1 << 13
            });
        }
        // TX FIFO empty alone does not prove that the final byte was sent.
        self.wait(start, |r| {
            // Recheck errors alongside STOP: an abort can arrive after the
            // preceding error() read and itself generate STOP.
            r.read(RAW) & (STOP | ABORT | 1 | (1 << 14)) == STOP && r.read(STATUS) & 1 == 0
        })?;
        Ok(())
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl core::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, vec, vec::Vec};
    #[test]
    fn setup_errors_have_standard_error_kinds() {
        use embedded_hal::i2c::Error as _;
        assert_eq!(Error::InvalidFrequency.kind(), ErrorKind::Other);
        assert_eq!(Error::InvalidPins.kind(), ErrorKind::Other);
        assert_eq!(Error::UnsupportedRevision.kind(), ErrorKind::Other);
    }
    #[derive(Default)]
    struct Model {
        enabled: u32,
        raw: u32,
        source: u32,
        time: u64,
        commands: Vec<u32>,
        rx: VecDeque<u8>,
        next_byte: u8,
        abort_on: Option<usize>,
        stuck_disable: bool,
        suppress_stop: bool,
        tx_full: bool,
        rx_stall: bool,
        late_abort: bool,
    }
    impl Registers for Model {
        fn read(&mut self, offset: usize) -> u32 {
            match offset {
                ENABLED => self.enabled,
                RAW => {
                    let value = self.raw;
                    if self.late_abort && value & STOP != 0 {
                        // Abort becomes visible between error() and the STOP
                        // predicate, as can happen with real hardware.
                        self.raw |= ABORT;
                        self.late_abort = false;
                    }
                    value
                }
                ABORT_SOURCE => self.source,
                STATUS => u32::from(self.enabled != 0 && self.raw & STOP == 0),
                TX_LEVEL => 8 * u32::from(self.tx_full),
                RX_LEVEL => self.rx.len() as u32,
                CMD => u32::from(self.rx.pop_front().expect("RX underflow")),
                _ => 0,
            }
        }
        fn write(&mut self, offset: usize, value: u32) {
            match offset {
                ENABLE if !self.stuck_disable || value != 0 => self.enabled = value & 1,
                CLEAR => self.raw &= !value,
                CMD => {
                    self.raw &= !(1 << 13);
                    self.commands.push(value);
                    if self.abort_on == Some(self.commands.len()) {
                        self.raw |= ABORT;
                        return;
                    }
                    if value & 256 != 0 && !self.rx_stall {
                        self.rx.push_back(self.next_byte);
                        self.next_byte = self.next_byte.wrapping_add(1);
                        assert!(self.rx.len() <= 8);
                    }
                    if !self.suppress_stop {
                        self.raw |= value & STOP;
                    }
                    if value & STOP == 0 {
                        self.raw |= 1 << 13;
                    }
                }
                _ => (),
            }
        }
        fn now(&mut self) -> u64 {
            self.time += 1000;
            self.time
        }
    }
    #[test]
    fn long_read_and_adjacent_operations_preserve_bus_boundaries() {
        let mut e = Engine::new(Model::default());
        let mut a = [0; 12];
        let mut b = [0; 3];
        e.transaction(
            0x5d,
            &mut [
                Operation::Write(&[0x81]),
                Operation::Write(&[0x40]),
                Operation::Read(&mut a),
                Operation::Read(&mut b),
                Operation::Write(&[7]),
            ],
        )
        .unwrap();
        let mut expected = vec![0x81, 0x40, 0x500];
        expected.extend_from_slice(&[0x100; 14]);
        expected.push(0x607);
        assert_eq!(e.registers.commands, expected);
        assert_eq!(a, core::array::from_fn(|n| n as u8));
        assert_eq!(b, [12, 13, 14]);
        assert_eq!(e.registers.enabled, 0);
    }
    #[test]
    fn nack_and_arbitration_are_reported_before_stop_and_can_retry() {
        for (source, error) in [
            (1, Error::NoAcknowledge(NoAcknowledgeSource::Address)),
            (8, Error::NoAcknowledge(NoAcknowledgeSource::Data)),
            (4096, Error::ArbitrationLost),
        ] {
            let mut e = Engine::new(Model {
                source,
                abort_on: Some(1),
                ..Model::default()
            });
            assert_eq!(
                e.transaction(0x5d, &mut [Operation::Write(&[1])]),
                Err(error)
            );
            assert_eq!(e.registers.enabled, 0);
            e.registers.abort_on = None;
            e.transaction(0x5d, &mut [Operation::Write(&[2])]).unwrap();
        }
    }
    #[test]
    fn every_hardware_wait_is_bounded_and_failed_cleanup_is_sticky() {
        for model in [
            Model {
                tx_full: true,
                ..Model::default()
            },
            Model {
                rx_stall: true,
                ..Model::default()
            },
            Model {
                suppress_stop: true,
                ..Model::default()
            },
        ] {
            let mut e = Engine::new(model);
            assert_eq!(
                e.transaction(0x5d, &mut [Operation::Read(&mut [0])]),
                Err(Error::Timeout)
            );
            assert_eq!(e.registers.enabled, 0);
        }
        let mut e = Engine::new(Model {
            enabled: 1,
            stuck_disable: true,
            ..Model::default()
        });
        assert_eq!(
            e.transaction(0x5d, &mut [Operation::Write(&[1])]),
            Err(Error::Timeout)
        );
        assert_eq!(
            e.transaction(0x5d, &mut [Operation::Write(&[1])]),
            Err(Error::Fault)
        );
        assert!(e.registers.commands.is_empty());
    }
    #[test]
    fn invalid_requests_emit_nothing_and_single_read_stops() {
        let mut e = Engine::new(Model::default());
        assert_eq!(
            e.transaction(0x80, &mut [Operation::Write(&[1])]),
            Err(Error::InvalidAddress)
        );
        assert_eq!(
            e.transaction(1, &mut [Operation::Write(&[1]), Operation::Read(&mut [])]),
            Err(Error::EmptyOperation)
        );
        e.transaction(1, &mut []).unwrap();
        assert!(e.registers.commands.is_empty());
        e.transaction(1, &mut [Operation::Read(&mut [0])]).unwrap();
        assert_eq!(e.registers.commands, [0x300]);
    }

    #[test]
    fn abort_arriving_with_stop_cannot_be_reported_as_success() {
        let mut e = Engine::new(Model {
            source: 8,
            late_abort: true,
            ..Model::default()
        });
        assert_eq!(
            e.transaction(0x5d, &mut [Operation::Write(&[1])]),
            Err(Error::NoAcknowledge(NoAcknowledgeSource::Data))
        );
        assert_eq!(e.registers.enabled, 0);
    }

    #[test]
    fn segments_wait_for_ack_and_repeat_start_then_release() {
        let mut e = Engine::new(Model::default());
        e.segment(0x50, &mut [Operation::Write(&[0x12])], false)
            .unwrap();
        assert_eq!(e.registers.enabled, 1);
        assert_eq!(e.held_address, Some(0x50));
        e.segment(0x50, &mut [Operation::Read(&mut [0; 2])], true)
            .unwrap();
        assert_eq!(e.registers.commands, [0x12, 0x500, 0x300]);
        assert_eq!(e.registers.enabled, 0);
        assert_eq!(e.held_address, None);
    }

    #[test]
    fn held_address_change_aborts_without_sending_to_wrong_target() {
        let mut e = Engine::new(Model::default());
        e.segment(0x50, &mut [Operation::Write(&[1])], false)
            .unwrap();
        assert_eq!(
            e.segment(0x51, &mut [Operation::Write(&[2])], true),
            Err(Error::InvalidAddress)
        );
        assert_eq!(e.registers.commands, [1]);
        assert_eq!(e.registers.enabled, 0);
    }
}
