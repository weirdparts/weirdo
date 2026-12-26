use super::*;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fabric {
    #[serde(default)]
    pub cores: BTreeMap<String, Core>,
    /// Contents of the other files that the cores' sources use, by path, read
    /// when the project is resolved.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
    /// Pins with the pad's weak pull-up on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pull_ups: Vec<String>,
    /// Output pins with slow edges, for less ringing and interference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slow_slew: Vec<String>,
    /// Output pins that only pull low; a high output lets the pin float.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_drain: Vec<String>,
    /// Output pins at the pad's lower drive strength instead of full drive.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub low_drive: Vec<String>,
    /// Pins whose pad keeps the last level when nothing drives them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bus_hold: Vec<String>,
    /// Seconds each place-and-route attempt may take; large designs need
    /// more than the default 120.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_seconds: Option<u32>,
    /// Pack for size: registers use the tiles' native clock-enable lines and
    /// logic is mapped with ABC9. Uses about a fifth fewer slices; routing
    /// takes longer, so set `route_seconds` too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dense: bool,
    /// Build adders from LUTs instead of the carry chain. Costs slices, but a
    /// design that fills most of the chip may only route this way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lut_adders: bool,
    /// Build the image even when a path misses the clock, reporting the miss
    /// as a warning. The timing model uses the vendor's worst-case corner
    /// (slow silicon, hot, low supply), so a design can run faster on a board
    /// than it times; check it on the board.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_timing_failure: bool,
    /// What the PLL runs from: `"crystal"` (the default) or `"oscillator"`,
    /// the fabric's RC oscillator, for boards without a crystal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pll_input: Option<PllInput>,
    /// Fabric and system clock in megahertz, up to [`MAX_CLOCK_MHZ`] and one
    /// the PLL makes exactly (see [`pll_makes`]). Defaults
    /// to 10, or 20 with USB. A design that cannot meet it does not build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_mhz: Option<u32>,
    /// Clock of the fabric cores in megahertz: `clock_mhz` divided by a whole
    /// number, or a faster rate the PLL makes beside it. The processor and its
    /// bus run at `clock_mhz`; the cores run on a second global clock from the
    /// PLL and are timed at this rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_mhz: Option<u32>,
    /// External clock for autonomous project cores. The qualified Q32 profile
    /// uses PIN21, buffer 0 and at most 6 MHz, with no processor connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_clock: Option<ExternalClock>,
    /// Timing exceptions and pin delays.
    #[serde(default, skip_serializing_if = "Timing::is_empty")]
    pub timing: Timing,
    /// Signals that the IDE can record while the circuit runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
}

/// `[fabric.capture]`: 512 samples of the cores' signals, up to 18 bits at a time.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// `core.signal`, with the bits of a wide one: `edges.count[15:0]`. Name
    /// the module instances in between for a signal further inside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<String>,
    /// Signals that the IDE can set while the circuit runs, up to 32 bits each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<String>,
}

/// How the PIN21 global clock gate accepts IO5.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EnableMode {
    /// Sample IO5 at the falling edge of PIN21. This is the default.
    Registered,
    /// Direct AND. Change IO5 only while PIN21 is low to avoid partial pulses.
    Combinational,
}

/// A bounded external source; `max_hz` is the fastest rate the driver may supply.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExternalClock {
    /// Board pin name or alias, resolving to the qualified PIN21 input.
    pub pin: String,
    /// Maximum external input frequency in hertz, including frequency tolerance.
    pub max_hz: u32,
    /// PIN21 physical clock buffer (0..=4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer: Option<u8>,
    /// Optional IO5 enable. By default, hold it stable around the falling
    /// edge of the external clock. A stopped clock cannot update the sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable: Option<String>,
    /// Select a gate mode only when IO5 is assigned as the enable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable_mode: Option<EnableMode>,
    /// Independent IO5 clock. Each core receives it as `clk2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<String>,
    /// IO5 physical buffer (0..=4). Defaults to 1, or 0 when PIN21 uses 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_buffer: Option<u8>,
    /// Maximum IO5 burst rate in Hz. Omit for the original stepped-clock profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_max_hz: Option<u32>,
}

impl ExternalClock {
    /// Resolve the physical IO5 buffer only when a second clock is present.
    pub fn io5_buffer(&self) -> Option<u8> {
        self.second.as_ref().map(|_| {
            self.second_buffer
                .unwrap_or(u8::from(self.buffer != Some(1)))
        })
    }
}

/// `[fabric.timing]`: what the router may relax or must add to its checks.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    /// Cores whose registers may take this many clocks to receive data, for
    /// logic that only uses a result every few clocks. Here and below, a
    /// register such as `dim.total` can stand for its whole core.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub multicycle: BTreeMap<String, u32>,
    /// Cores whose registers are not timed at all, such as synchronizers of
    /// signals from another clock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub false_paths: Vec<String>,
    /// Exceptions between launch and capture core register groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<TimingPath>,
    /// Input pins whose signal arrives this many nanoseconds after the clock
    /// edge, relative to the clock at the fabric's registers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_delay_ns: BTreeMap<String, f64>,
    /// Output pins whose signal must be at the pin this many nanoseconds
    /// before the next clock edge.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub output_delay_ns: BTreeMap<String, f64>,
}

/// One `[[fabric.timing.paths]]` source/destination exception.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TimingPath {
    /// Core or register that launches the path.
    pub from: String,
    /// Core or register that captures the path.
    pub to: String,
    /// Capture cycles on a shared clock. Existing destination exceptions remain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicycle: Option<u32>,
    /// Omit setup and hold checks only between these two register groups.
    #[serde(default)]
    pub false_path: bool,
}

impl Timing {
    fn is_empty(&self) -> bool {
        self == &Timing::default()
    }
}

/// The fabric PLL's reference clock.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PllInput {
    /// The 8 MHz crystal.
    Crystal,
    /// The fabric's RC oscillator, about 8 MHz; keep it on frequency with
    /// `weird_hal::chip::fcb::OscillatorTrim`.
    Oscillator,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Core {
    /// Name of a library core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<String>,
    /// Verilog or VHDL file of the project that defines `module`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// Contents of `source`, read when the project is resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verilog: Option<String>,
    /// 32-bit registers a project module puts on the bus.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub registers: u32,
    /// Library core port to board pin.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, String>,
    /// Project module input port to board pin.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    /// Project module output port to board pin.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, String>,
    /// Project module bidirectional pin to board pin. A pin `sda` is the
    /// module ports `sda_in`, `sda_out` and `sda_oe`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inouts: BTreeMap<String, String>,
    /// The project module has an `irq` output: a level that interrupts the
    /// processor while it is high.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupt: bool,
    /// The project module masters the processor's bus through its AHB-lite
    /// ports `m_haddr`, `m_htrans`, `m_hwrite`, `m_hsize`, `m_hburst` and
    /// `m_hwdata` (outputs) and `m_hrdata`, `m_hready` and `m_hresp`
    /// (inputs). One core at most.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub master: bool,
    /// Verilog parameters or VHDL generics, by lowercase name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, u32>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl Fabric {
    pub fn validate(&self) -> Result<()> {
        instances(self).map(drop)
    }

    /// Whether a `uart0` core routes the processor's UART0 to pins.
    pub fn has_uart0(&self) -> bool {
        self.cores
            .values()
            .any(|core| core.core.as_deref() == Some("uart0"))
    }
}
