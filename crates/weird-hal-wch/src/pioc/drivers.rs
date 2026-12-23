//! High-level drivers built on the ready-made programs.
use super::{Error, Pioc, programs};
use programs::{nec, onewire, ws2812};

const MHZ: u64 = 48;

fn reply(value: u8) -> Result<(), Error> {
    if value == 0 {
        Ok(())
    } else {
        Err(Error::Reply(value))
    }
}

// ----------------------------------------------------------------- WS2812

/// WS2812/SK6812 ("NeoPixel") strip on IO0, up to [`Ws2812::CAPACITY`] bytes
/// (1300 RGB LEDs). Colours stream straight into the PIOC SRAM; the PIOC's
/// bit codec times every bit, so interrupts and USB service do not disturb
/// the waveform. Implements `smart_leds_trait::SmartLedsWrite` (blocking)
/// and `SmartLedsWriteAsync` for `RGB8` in GRB wire order.
pub struct Ws2812 {
    pioc: Pioc,
    latch_us: u32,
}

impl Ws2812 {
    /// Largest frame in bytes.
    pub const CAPACITY: usize = ws2812::CAPACITY;

    /// Load the WS2812 program. Needs IO0. The strip latches after 300 us low.
    #[allow(clippy::result_large_err)]
    pub fn new(mut pioc: Pioc) -> Result<Self, (Error, Pioc)> {
        if !pioc.route().io0 {
            return Err((Error::MissingPin, pioc));
        }
        if let Err(e) = pioc.run(&ws2812::PROGRAM) {
            return Err((e, pioc));
        }
        Ok(Self {
            pioc,
            latch_us: 300,
        })
    }
    /// Low time the PIOC holds after each frame before answering (WS2812B: 280 us).
    pub fn set_latch_us(&mut self, micros: u32) {
        self.latch_us = micros;
    }
    /// Stop and return the PIOC.
    pub fn into_inner(self) -> Pioc {
        self.pioc
    }

    /// Copy bytes into the frame buffer and restart the program, so a
    /// cancelled earlier frame cannot interfere; returns the count.
    fn stage(&mut self, bytes: impl Iterator<Item = u8>) -> Result<u16, Error> {
        self.pioc.reset();
        let base = usize::from(ws2812::DATA_WORD) * 2;
        let mut n = 0;
        for b in bytes {
            if n == Self::CAPACITY {
                self.pioc.start();
                return Err(Error::TooLarge);
            }
            self.pioc.write_sram_bytes(base + n, &[b])?;
            n += 1;
        }
        self.pioc.start();
        let params = ws2812::parameters(n as u16, 48_000_000, self.latch_us);
        self.pioc.write_data(0, &params);
        Ok(n as u16)
    }

    fn frame_clocks(&self, bytes: u16) -> u64 {
        u64::from(bytes) * 8 * u64::from(ws2812::period_register(48_000_000))
            + u64::from(self.latch_us) * MHZ
    }

    /// Send raw bytes (GRB per LED, or GRBW for RGBW parts) and wait for the latch.
    pub fn blocking_write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let n = self.stage(bytes.iter().copied())?;
        if n == 0 {
            return Ok(());
        }
        let clocks = self.frame_clocks(n);
        reply(self.pioc.blocking_transact(ws2812::CMD_SEND, clocks)?)
    }
    /// Async [`blocking_write_bytes`](Self::blocking_write_bytes), completing on the PIOC interrupt.
    pub async fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let n = self.stage(bytes.iter().copied())?;
        if n == 0 {
            return Ok(());
        }
        reply(self.pioc.transact(ws2812::CMD_SEND).await)
    }
}

fn grb<T: Into<smart_leds_trait::RGB8>>(c: T) -> [u8; 3] {
    let c = c.into();
    ws2812::grb(c.r, c.g, c.b)
}

impl smart_leds_trait::SmartLedsWrite for Ws2812 {
    type Error = Error;
    type Color = smart_leds_trait::RGB8;
    fn write<T, I>(&mut self, iterator: T) -> Result<(), Error>
    where
        T: IntoIterator<Item = I>,
        I: Into<Self::Color>,
    {
        let n = self.stage(iterator.into_iter().flat_map(grb))?;
        if n == 0 {
            return Ok(());
        }
        let clocks = self.frame_clocks(n);
        reply(self.pioc.blocking_transact(ws2812::CMD_SEND, clocks)?)
    }
}

impl smart_leds_trait::SmartLedsWriteAsync for Ws2812 {
    type Error = Error;
    type Color = smart_leds_trait::RGB8;
    async fn write<T, I>(&mut self, iterator: T) -> Result<(), Error>
    where
        T: IntoIterator<Item = I>,
        I: Into<Self::Color>,
    {
        let n = self.stage(iterator.into_iter().flat_map(grb))?;
        if n == 0 {
            return Ok(());
        }
        reply(self.pioc.transact(ws2812::CMD_SEND).await)
    }
}

// ----------------------------------------------------------------- 1-Wire

/// 1-Wire error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OneWireError {
    /// PIOC failure.
    Pioc(Error),
    /// No presence pulse after a reset.
    NoDevice,
    /// The bus was low before a reset: missing pull-up or a short.
    BusLow,
    /// ROM search: no device answered, or a CRC mismatch.
    Search(onewire::SearchError),
}
impl From<Error> for OneWireError {
    fn from(e: Error) -> Self {
        Self::Pioc(e)
    }
}

/// 1-Wire master on IO0 at standard speed; the PIOC times every slot.
/// Needs an external pull-up (4.7 kOhm to 3.3 V). Each operation blocks for
/// its bus time (a reset is about 1 ms, a byte about 0.6 ms).
pub struct OneWire {
    pioc: Pioc,
}

impl OneWire {
    /// Load the 1-Wire program. Needs IO0.
    #[allow(clippy::result_large_err)]
    pub fn new(mut pioc: Pioc) -> Result<Self, (Error, Pioc)> {
        if !pioc.route().io0 {
            return Err((Error::MissingPin, pioc));
        }
        if let Err(e) = pioc.run(&onewire::PROGRAM) {
            return Err((e, pioc));
        }
        Ok(Self { pioc })
    }
    /// Stop and return the PIOC.
    pub fn into_inner(self) -> Pioc {
        self.pioc
    }
    fn command(&mut self, cmd: u8, micros: u64) -> Result<u8, Error> {
        self.pioc.blocking_transact(cmd, micros * MHZ)
    }
    /// Reset pulse; `Ok` if a device answered with a presence pulse.
    pub fn reset(&mut self) -> Result<(), OneWireError> {
        match self.command(onewire::CMD_RESET, 1000)? {
            onewire::REPLY_OK => Ok(()),
            onewire::REPLY_NO_DEVICE => Err(OneWireError::NoDevice),
            onewire::REPLY_BUS_LOW => Err(OneWireError::BusLow),
            other => Err(Error::Reply(other).into()),
        }
    }
    fn write_with(&mut self, bytes: &[u8], last: u8) -> Result<(), OneWireError> {
        let chunks = bytes.chunks(onewire::BLOCK);
        let n = chunks.len();
        for (i, chunk) in chunks.enumerate() {
            self.pioc.write_data(0, &[chunk.len() as u8]);
            self.pioc.write_data(1, chunk);
            let cmd = if i + 1 == n { last } else { onewire::CMD_WRITE };
            reply(self.command(cmd, 80 * 8 * chunk.len() as u64)?)?;
        }
        Ok(())
    }
    /// Write bytes, LSB first.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), OneWireError> {
        self.write_with(bytes, onewire::CMD_WRITE)
    }
    /// Write bytes, then drive the bus high (strong pull-up for parasite
    /// power, e.g. after DS18B20 Convert T) until the next operation.
    pub fn write_bytes_strong(&mut self, bytes: &[u8]) -> Result<(), OneWireError> {
        self.write_with(bytes, onewire::CMD_WRITE_STRONG)
    }
    /// Read bytes.
    pub fn read_bytes(&mut self, bytes: &mut [u8]) -> Result<(), OneWireError> {
        for chunk in bytes.chunks_mut(onewire::BLOCK) {
            self.pioc.write_data(0, &[chunk.len() as u8]);
            reply(self.command(onewire::CMD_READ, 80 * 8 * chunk.len() as u64)?)?;
            self.pioc.read_data(1, chunk);
        }
        Ok(())
    }
    /// Write one bit.
    pub fn write_bit(&mut self, bit: bool) -> Result<(), OneWireError> {
        self.pioc.write_data(0, &[u8::from(bit)]);
        Ok(reply(self.command(onewire::CMD_WRITE_BIT, 100)?)?)
    }
    /// Read one bit.
    pub fn read_bit(&mut self) -> Result<bool, OneWireError> {
        reply(self.command(onewire::CMD_READ_BIT, 100)?)?;
        let mut b = [0];
        self.pioc.read_data(0, &mut b);
        Ok(b[0] & 1 != 0)
    }
    /// Reset and address one device (`MATCH ROM`).
    pub fn select(&mut self, rom: &[u8; 8]) -> Result<(), OneWireError> {
        self.reset()?;
        let mut frame = [onewire::MATCH_ROM; 9];
        frame[1..].copy_from_slice(rom);
        self.write_bytes(&frame)
    }
    /// Reset and address every device (`SKIP ROM`).
    pub fn skip(&mut self) -> Result<(), OneWireError> {
        self.reset()?;
        self.write_bytes(&[onewire::SKIP_ROM])
    }
    /// One ROM search pass; `Ok(None)` once every device was found.
    /// `command` is [`onewire::SEARCH_ROM`] or [`onewire::ALARM_SEARCH`].
    pub fn search_next(
        &mut self,
        search: &mut onewire::Search,
        command: u8,
    ) -> Result<Option<[u8; 8]>, OneWireError> {
        if search.finished() {
            return Ok(None);
        }
        match self.reset() {
            Err(OneWireError::NoDevice) => return Ok(None),
            other => other?,
        }
        self.write_bytes(&[command])?;
        search.begin();
        for bit in 0..64 {
            self.pioc.write_data(0, &[u8::from(search.direction(bit))]);
            reply(self.command(onewire::CMD_TRIPLET, 300)?)?;
            let mut r = [0];
            self.pioc.read_data(0, &mut r);
            search
                .record(bit, onewire::Triplet::from_register(r[0]))
                .map_err(OneWireError::Search)?;
        }
        search.end().map(Some).map_err(OneWireError::Search)
    }
    /// Iterate over every device ROM on the bus.
    pub fn devices(&mut self) -> Devices<'_> {
        Devices {
            bus: self,
            search: onewire::Search::new(),
            failed: false,
        }
    }
}

/// Iterator returned by [`OneWire::devices`].
pub struct Devices<'a> {
    bus: &'a mut OneWire,
    search: onewire::Search,
    failed: bool,
}
impl Iterator for Devices<'_> {
    type Item = Result<[u8; 8], OneWireError>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        match self.bus.search_next(&mut self.search, onewire::SEARCH_ROM) {
            Ok(Some(rom)) => Some(Ok(rom)),
            Ok(None) => None,
            Err(e) => {
                // Stop after reporting the error.
                self.failed = true;
                Some(Err(e))
            }
        }
    }
}

// ----------------------------------------------------------------- NEC

/// NEC infrared transmitter on IO0 (38 kHz carrier during marks; drive the
/// LED through a transistor). A frame takes about 68 ms.
pub struct NecTx {
    pioc: Pioc,
}

impl NecTx {
    /// Load the transmitter. Needs IO0.
    #[allow(clippy::result_large_err)]
    pub fn new(mut pioc: Pioc) -> Result<Self, (Error, Pioc)> {
        if !pioc.route().io0 {
            return Err((Error::MissingPin, pioc));
        }
        if let Err(e) = pioc.run(&nec::TX_PROGRAM) {
            return Err((e, pioc));
        }
        Ok(Self { pioc })
    }
    /// Stop and return the PIOC.
    pub fn into_inner(self) -> Pioc {
        self.pioc
    }
    /// Send a frame (addresses above 255 use extended NEC) and wait for it to end.
    pub fn send(&mut self, address: u16, command: u8) -> Result<(), Error> {
        self.pioc.write_data(0, &nec::encode(address, command));
        reply(self.pioc.blocking_transact(nec::CMD_FRAME, 80_000 * MHZ)?)
    }
    /// Async [`send`](Self::send).
    pub async fn send_async(&mut self, address: u16, command: u8) -> Result<(), Error> {
        self.pioc.write_data(0, &nec::encode(address, command));
        reply(self.pioc.transact(nec::CMD_FRAME).await)
    }
    /// Send a repeat code (every 108 ms while a key is held).
    pub fn repeat(&mut self) -> Result<(), Error> {
        reply(self.pioc.blocking_transact(nec::CMD_REPEAT, 20_000 * MHZ)?)
    }
}

/// A received NEC message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NecEvent {
    /// A frame with a valid command check byte.
    Command(nec::Command),
    /// The key is still held.
    Repeat,
    /// A frame whose command check byte is wrong, as received.
    Invalid([u8; 4]),
}

/// NEC infrared receiver on IO0 for an active-low demodulating module
/// (TSOP382xx). Decoding runs on the PIOC; the host wakes once per message.
pub struct NecRx {
    pioc: Pioc,
}

impl NecRx {
    /// Load the receiver. Needs IO0.
    #[allow(clippy::result_large_err)]
    pub fn new(mut pioc: Pioc) -> Result<Self, (Error, Pioc)> {
        if !pioc.route().io0 {
            return Err((Error::MissingPin, pioc));
        }
        if let Err(e) = pioc.run(&nec::RX_PROGRAM) {
            return Err((e, pioc));
        }
        Ok(Self { pioc })
    }
    /// Stop and return the PIOC.
    pub fn into_inner(self) -> Pioc {
        self.pioc
    }
    fn event(&mut self, code: u8) -> NecEvent {
        if code == nec::REPLY_REPEAT {
            return NecEvent::Repeat;
        }
        let mut bytes = [0; 4];
        self.pioc.read_data(0, &mut bytes);
        nec::decode(bytes).map_or(NecEvent::Invalid(bytes), NecEvent::Command)
    }
    /// The next message, if one arrived.
    pub fn try_receive(&mut self) -> Option<NecEvent> {
        let code = self.pioc.try_receive()?;
        Some(self.event(code))
    }
    /// Wait for the next message on the PIOC interrupt.
    pub async fn receive(&mut self) -> NecEvent {
        let code = self.pioc.receive().await;
        self.event(code)
    }
    /// Messages overwritten before they were read since the program started.
    pub fn overruns(&self) -> u8 {
        let mut b = [0];
        self.pioc.read_data(nec::REG_OVERRUNS, &mut b);
        b[0]
    }
}
