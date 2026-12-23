//! Interned names. `Id(0)` is the empty string.

use std::collections::HashMap;

/// An interned string, compared and hashed by index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u32);

impl Id {
    /// The empty name.
    pub const NONE: Id = Id(0);

    /// Whether this is the empty name.
    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

/// The table of interned strings.
#[derive(Clone, Debug)]
pub struct Interner {
    names: Vec<Box<str>>,
    index: HashMap<Box<str>, Id>,
}

impl Default for Interner {
    fn default() -> Self {
        let mut interner = Interner {
            names: Vec::new(),
            index: HashMap::new(),
        };
        interner.intern("");
        for name in PREDEFINED {
            interner.intern(name);
        }
        interner
    }
}

impl Interner {
    /// Intern `name`.
    pub fn intern(&mut self, name: &str) -> Id {
        if let Some(&id) = self.index.get(name) {
            return id;
        }
        let id = Id(self.names.len() as u32);
        self.names.push(name.into());
        self.index.insert(name.into(), id);
        id
    }

    /// The id of `name` if it has been interned.
    pub fn lookup(&self, name: &str) -> Option<Id> {
        self.index.get(name).copied()
    }

    /// Number of interned strings.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether only the empty name is interned (never, after construction).
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The string of `id`.
    pub fn str(&self, id: Id) -> &str {
        &self.names[id.0 as usize]
    }
}

macro_rules! predefined {
    ($($ident:ident = $name:literal),* $(,)?) => {
        const PREDEFINED: &[&str] = &[$($name),*];
        #[allow(non_camel_case_types, clippy::upper_case_acronyms, dead_code)]
        #[repr(u32)]
        enum Index {
            Empty = 0,
            $($ident),*
        }
        /// Names interned up front, usable as constants: every `AGRV2K_ID`
        /// literal of `agrv2k.cc`. A name's constant drops `[`/`]`, turns other
        /// non-alphanumeric runs into `_`, trims `_` and upper-cases:
        /// `I[0]` is `I0`, `$_DFF_PP0_` is `DFF_PP0`, `router2/histCongWeight`
        /// is `ROUTER2_HISTCONGWEIGHT`.
        pub mod ids {
            use super::{Id, Index};
            $(
                #[allow(missing_docs)]
                pub const $ident: Id = Id(Index::$ident as u32);
            )*
        }
    };
}

predefined! {
    GENERIC_SLICE = "GENERIC_SLICE",
    GND = "GND",
    VCC = "VCC",
    BEL = "BEL",
    NEXTPNR_BEL = "NEXTPNR_BEL",
    BEL_STRENGTH = "BEL_STRENGTH",
    ROUTING = "ROUTING",
    Q = "Q",
    F = "F",
    D = "D",
    CLK = "CLK",
    CIN = "CIN",
    COUT = "COUT",
    I0 = "I[0]",
    I1 = "I[1]",
    I2 = "I[2]",
    I3 = "I[3]",
    FF_USED = "FF_USED",
    INIT = "INIT",
    K = "K",
    DFF_PP0 = "$_DFF_PP0_",
    NEXTPNR_IBUF = "$nextpnr_ibuf",
    NEXTPNR_IOBUF = "$nextpnr_iobuf",
    NEXTPNR_OBUF = "$nextpnr_obuf",
    A = "A",
    AG32_FA = "AG32_FA",
    AGRV2K_CLOCK_CLASS = "AGRV2K_CLOCK_CLASS",
    AGRV2K_CLOCK_OWNER_NET = "AGRV2K_CLOCK_OWNER_NET",
    AGRV2K_CLOCK_SCHEMA = "AGRV2K_CLOCK_SCHEMA",
    AGRV2K_CLOCK_SOURCE_CATALOG_SHA256 = "AGRV2K_CLOCK_SOURCE_CATALOG_SHA256",
    AGRV2K_CLOCK_SOURCE_CLASS = "AGRV2K_CLOCK_SOURCE_CLASS",
    AGRV2K_CLOCK_SOURCE_PROFILE = "AGRV2K_CLOCK_SOURCE_PROFILE",
    AGRV2K_CLOCK_TOPOLOGY_SHA256 = "AGRV2K_CLOCK_TOPOLOGY_SHA256",
    AGRV2K_REQUIRED_ROUTE = "AGRV2K_REQUIRED_ROUTE",
    AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256 = "AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256",
    AGRV2K_SPECIAL_ROUTE_CLASS = "AGRV2K_SPECIAL_ROUTE_CLASS",
    AGRV2K_SPECIAL_ROUTE_DEVICE = "AGRV2K_SPECIAL_ROUTE_DEVICE",
    AGRV2K_SPECIAL_ROUTE_ENABLED = "AGRV2K_SPECIAL_ROUTE_ENABLED",
    AGRV2K_SPECIAL_ROUTE_LANE = "AGRV2K_SPECIAL_ROUTE_LANE",
    AGRV2K_SPECIAL_ROUTE_PACKAGE = "AGRV2K_SPECIAL_ROUTE_PACKAGE",
    AGRV2K_SPECIAL_ROUTE_PROFILE = "AGRV2K_SPECIAL_ROUTE_PROFILE",
    AGRV2K_SPECIAL_ROUTE_SCHEMA = "AGRV2K_SPECIAL_ROUTE_SCHEMA",
    AGRV2K_SPECIAL_ROUTE_VERSION = "AGRV2K_SPECIAL_ROUTE_VERSION",
    AGRV2K_ASYNC_CLEAR_NET = "AGRV2K_ASYNC_CLEAR_NET",
    AGRV2K_BRAM_OUTPUT_BRIDGE = "AGRV2K_BRAM_OUTPUT_BRIDGE",
    AGRV2K_BRAM_PINPACKED = "AGRV2K_BRAM_PINPACKED",
    AGRV2K_CARRY_A_Q_FEEDBACK = "AGRV2K_CARRY_A_Q_FEEDBACK",
    AGRV2K_CARRY_CHAIN = "AGRV2K_CARRY_CHAIN",
    AGRV2K_CARRY_D_DEFAULT_HIGH = "AGRV2K_CARRY_D_DEFAULT_HIGH",
    AGRV2K_CARRY_LENGTH = "AGRV2K_CARRY_LENGTH",
    AGRV2K_CARRY_POSITION = "AGRV2K_CARRY_POSITION",
    AGRV2K_CARRY_PROFILE = "AGRV2K_CARRY_PROFILE",
    AGRV2K_CARRY_ROLE = "AGRV2K_CARRY_ROLE",
    AGRV2K_CARRY_SCHEMA = "AGRV2K_CARRY_SCHEMA",
    AGRV2K_CLOCK_ENABLE_NET = "AGRV2K_CLOCK_ENABLE_NET",
    AGRV2K_DENSE_MCU_ODD_OK = "AGRV2K_DENSE_MCU_ODD_OK",
    AGRV2K_DISTRIBUTION_ROOT = "AGRV2K_DISTRIBUTION_ROOT",
    AGRV2K_DUAL_LUT_CONST = "AGRV2K_DUAL_LUT_CONST",
    AGRV2K_ENABLE_GROUP_ID = "AGRV2K_ENABLE_GROUP_ID",
    AGRV2K_IO_DATA_GND = "AGRV2K_IO_DATA_GND",
    AGRV2K_IO_PINPACKED = "AGRV2K_IO_PINPACKED",
    AGRV2K_LUT_PIN_PERM = "AGRV2K_LUT_PIN_PERM",
    AGRV2K_LUT_PRESWAP_INIT = "AGRV2K_LUT_PRESWAP_INIT",
    AGRV2K_MCU_ENDPOINT_INTERFACE = "AGRV2K_MCU_ENDPOINT_INTERFACE",
    AGRV2K_MCU_ENDPOINT_LANE = "AGRV2K_MCU_ENDPOINT_LANE",
    AGRV2K_MCU_ENDPOINT_MODE = "AGRV2K_MCU_ENDPOINT_MODE",
    AGRV2K_MCU_ENDPOINT_VERSION = "AGRV2K_MCU_ENDPOINT_VERSION",
    AGRV2K_MCU_ENTRY_ROW = "AGRV2K_MCU_ENTRY_ROW",
    AGRV2K_MCU_PINPACKED = "AGRV2K_MCU_PINPACKED",
    AGRV2K_NATIVE_DIRECT_D_COUNT = "AGRV2K_NATIVE_DIRECT_D_COUNT",
    AGRV2K_NATIVE_DIRECT_D_POOL = "AGRV2K_NATIVE_DIRECT_D_POOL",
    AGRV2K_NATIVE_DIRECT_D_REGION = "AGRV2K_NATIVE_DIRECT_D_REGION",
    AGRV2K_NATIVE_ENDPOINT_MODE = "AGRV2K_NATIVE_ENDPOINT_MODE",
    AGRV2K_OMUX_SEL = "AGRV2K_OMUX_SEL",
    AGRV2K_PAD_INPUT_IDENTITY = "AGRV2K_PAD_INPUT_IDENTITY",
    AGRV2K_PIN10_ENTRY_PROBE = "AGRV2K_PIN10_ENTRY_PROBE",
    AGRV2K_PIN25_VENDOR_STAGE = "AGRV2K_PIN25_VENDOR_STAGE",
    AGRV2K_REGISTER_INPUT_MODE = "AGRV2K_REGISTER_INPUT_MODE",
    AGRV2K_ROUTE_THROUGH = "AGRV2K_ROUTE_THROUGH",
    AGRV2K_SHARED_CONTROL_MODE = "AGRV2K_SHARED_CONTROL_MODE",
    AGRV2K_SOFT_RIPPLE_REGION = "AGRV2K_SOFT_RIPPLE_REGION",
    AGRV2K_SOURCE_TYPED_XBAR = "AGRV2K_SOURCE_TYPED_XBAR",
    AGRV2K_TILE_CONTROL = "AGRV2K_TILE_CONTROL",
    ALTA_BRAM9K = "ALTA_BRAM9K",
    ADDRESSA2 = "AddressA[2]",
    B = "B",
    C = "C",
    CARRY = "CARRY",
    CARRY_QFB_A = "CARRY_QFB_A",
    CARRY_SEAM = "CARRY_SEAM",
    CLKIN = "CLKIN",
    CLK0 = "Clk0",
    CLK1 = "Clk1",
    CLKEN0 = "ClkEn0",
    CLKEN1 = "ClkEn1",
    DFF = "DFF",
    DFFE = "DFFE",
    DIN = "DIN",
    DOUT = "DOUT",
    DATAINA0 = "DataInA[0]",
    DATAINA1 = "DataInA[1]",
    DATAINA2 = "DataInA[2]",
    DATAOUTA13 = "DataOutA[13]",
    DATAOUTA14 = "DataOutA[14]",
    EN = "EN",
    F0 = "F0",
    F2 = "F2",
    GCLK0 = "GCLK0",
    GCLK0_BRAM_BRANCH = "GCLK0_BRAM_BRANCH",
    GCLK0_BRAM_ROOT = "GCLK0_BRAM_ROOT",
    GCLK0_ENTRY = "GCLK0_ENTRY",
    GCLK0_SLICE_LEAF = "GCLK0_SLICE_LEAF",
    GENERIC_IOB = "GENERIC_IOB",
    I = "I",
    LOCAL_QIN = "LOCAL_QIN",
    LUT = "LUT",
    LUTPERM = "LUTPERM",
    MCU_AHB_HREADY = "MCU_AHB_HREADY",
    MCU_AHB_HREADYOUT = "MCU_AHB_HREADYOUT",
    MCU_AHB_HRESP = "MCU_AHB_HRESP",
    MCU_DIN = "MCU_DIN",
    MCU_DOUT = "MCU_DOUT",
    MCU_SLAVE_AHB_HBURST0 = "MCU_SLAVE_AHB_HBURST0",
    MCU_SLAVE_AHB_HBURST1 = "MCU_SLAVE_AHB_HBURST1",
    MCU_SLAVE_AHB_HBURST2 = "MCU_SLAVE_AHB_HBURST2",
    MCU_SLAVE_AHB_HREADY = "MCU_SLAVE_AHB_HREADY",
    MCU_SLAVE_AHB_HSEL = "MCU_SLAVE_AHB_HSEL",
    MCU_SLAVE_AHB_HSIZE0 = "MCU_SLAVE_AHB_HSIZE0",
    MCU_SLAVE_AHB_HSIZE1 = "MCU_SLAVE_AHB_HSIZE1",
    MCU_SLAVE_AHB_HSIZE2 = "MCU_SLAVE_AHB_HSIZE2",
    MCU_SLAVE_AHB_HTRANS0 = "MCU_SLAVE_AHB_HTRANS0",
    MCU_SLAVE_AHB_HTRANS1 = "MCU_SLAVE_AHB_HTRANS1",
    MCU_SLAVE_AHB_HWRITE = "MCU_SLAVE_AHB_HWRITE",
    O = "O",
    OMUXFB = "OMUXFB",
    PAD = "PAD",
    R = "R",
    REA = "ReA",
    SLICE_QFB = "SLICE_QFB",
    SUM = "SUM",
    TCLK = "TCLK",
    VALUE = "VALUE",
    WEA = "WeA",
    WEB = "WeB",
    X13Y4_TILECLKMUX01 = "X13Y4_TileClkMUX01",
    AGRV2K_CLOCK_DOMAIN = "agrv2k_clock_domain",
    AGRV2K_DIRECT_D_FEEDBACK = "agrv2k_direct_d_feedback",
    AGRV2K_DIRECT_D_OBSERVE_F = "agrv2k_direct_d_observe_f",
    AGRV2K_DIRECT_D_ORIGIN = "agrv2k_direct_d_origin",
    AGRV2K_LANE_HELD = "agrv2k_lane_held",
    AGRV2K_LOCAL_QIN_FEEDBACK = "agrv2k_local_qin_feedback",
    AGRV2K_PAD_SYNC_GROUP = "agrv2k_pad_sync_group",
    AGRV2K_PAD_SYNC_STAGE = "agrv2k_pad_sync_stage",
    AGRV2K_REGISTERED_PAD_INPUT = "agrv2k_registered_pad_input",
    DISABLE_IOBS = "disable_iobs",
    DONT_TOUCH = "dont_touch",
    HDLNAME = "hdlname",
    KEEP = "keep",
    MODULE_NOT_DERIVED = "module_not_derived",
    ROUTER2_HISTCONGWEIGHT = "router2/histCongWeight",
    SRC = "src",
    TIMING_CLOCK_NET = "timing_clock_net",
    INPUT_USED = "INPUT_USED",
    OUTPUT_USED = "OUTPUT_USED",
    ENABLE_USED = "ENABLE_USED",
    Y = "Y",
    E = "E",
    TBUF = "$_TBUF_",
    TARGET_FREQ = "target_freq",
    I4 = "I[4]",
}
