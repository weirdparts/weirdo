//! Digest-bound GCLK0 source catalog (`clock_resources.py`).

use crate::csv::Table;
use anyhow::{Result, bail};
use std::path::Path;

pub const CLASS: &str = "GCLK0";
pub const SPINE: &str = "GCLK0";
pub const LEGACY_QUARANTINE_NAME: &str = "clock_legacy_extra_leaves.json";
const SOURCE_CATALOG_NAME: &str = "clock_source_profiles_l48.csv";
pub const PIN0_SOURCE_CATALOG_NAME: &str = "clock_source_profiles_q32_pin0.csv";
pub const PIN0_SOURCE_CATALOG_SHA256: &str =
    "cd2c1d39710ff100a34aa5cf747812b4877f57cfb487444596feae4be15713c4";
const EXPECTED_SOURCE_CATALOG_SHA256: &str =
    "0166c3d2eaec1bc7e2832b33d6e7d9afcfb79d23c5d4f185762bf6356d53b1cd";
pub const EXPECTED_TOPOLOGY_SHA256: &str =
    "57c7c819bf1ccddbe16243f2349597620743f047b6f2ccbc133378d44043f26d";
pub const MULTISITE_TOPOLOGY_SHA256: &str =
    "b0ac7c2d5e93b5c922610d6528e5f785d81ad7d420df99ac29c8c74adcf4b505";

/// Which clock branches are present in this device graph. The two-array
/// allocation profile remains restricted to Y3/Y4.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BramSites {
    Y4,
    Pair,
    External,
}
pub const EXTERNAL_SITES: &str = "AGRV2K_PIN_RAM_SITES";

impl BramSites {
    fn select(multi: bool, external: bool) -> Self {
        if multi {
            Self::Pair
        } else if external {
            Self::External
        } else {
            Self::Y4
        }
    }
    pub fn options(o: &crate::Options) -> Self {
        Self::select(
            o.enabled("AGRV2K_BRAM_MULTISITE"),
            o.enabled(EXTERNAL_SITES),
        )
    }
    pub fn env(e: &crate::env::Env) -> Self {
        Self::select(
            e.is_set("AGRV2K_BRAM_MULTISITE"),
            e.get(EXTERNAL_SITES) == Some("1"),
        )
    }
    pub fn rows(self) -> &'static [i32] {
        match self {
            Self::Y4 => &[4],
            Self::Pair => &[3, 4],
            Self::External => &[1, 2, 3, 4],
        }
    }
    pub fn digest(self) -> &'static str {
        match self {
            Self::Y4 => EXPECTED_TOPOLOGY_SHA256,
            Self::Pair => MULTISITE_TOPOLOGY_SHA256,
            Self::External => "2f8c9898d46e7a641e52ff45d4ed31866e37b07255f216d67da8ecab73da42cf",
        }
    }
}
const SOURCE_FIELDS: [&str; 15] = [
    "schema",
    "device",
    "package",
    "profile",
    "source_class",
    "version",
    "admitted",
    "cell_type",
    "bel",
    "port",
    "root_wire",
    "entry_src",
    "entry_dst",
    "rate_policy",
    "evidence",
];
pub const BRAM_ROOT_EDGE: (&str, &str) = ("GCLK0", "X13Y0_BufMUX05");
pub const BRAM_BRANCH_EDGES: [(&str, &str); 2] = [
    ("X13Y0_BufMUX05", "X13Y4_SeamMUX01"),
    ("X13Y4_SeamMUX01", "X13Y4_TileClkMUX01"),
];

/// The existing four-site read corpus witnesses this same clock branch at
/// each RAM array. Multi-site builds must retain exact root and leaf names.
pub fn bram_site(bel: &str, sites: BramSites) -> Option<i32> {
    let y = match bel {
        "X13Y1_BRAM" => 1,
        "X13Y2_BRAM" => 2,
        "X13Y3_BRAM" => 3,
        "X13Y4_BRAM" => 4,
        _ => return None,
    };
    sites.rows().contains(&y).then_some(y)
}

pub fn bram_site_branches(y: i32) -> [(String, String); 2] {
    [
        ("X13Y0_BufMUX05".into(), format!("X13Y{y}_SeamMUX01")),
        (
            format!("X13Y{y}_SeamMUX01"),
            format!("X13Y{y}_TileClkMUX01"),
        ),
    ]
}

pub fn bram_branch_site(source: &str, destination: &str, sites: BramSites) -> Option<i32> {
    sites.rows().iter().copied().find(|&y| {
        bram_site_branches(y)
            .iter()
            .any(|(a, b)| a == source && b == destination)
    })
}

#[derive(Clone, Debug)]
pub struct ClockSourceProfile {
    pub profile: String,
    pub source_class: String,
    pub cell_type: String,
    pub bel: String,
    pub port: String,
    pub root_wire: String,
    pub entry_edge: Option<(String, String)>,
    pub admitted: bool,
    pub rate_policy: String,
}

pub struct ClockCatalog {
    pub profiles: Vec<ClockSourceProfile>,
    pub digest: String,
}

impl ClockCatalog {
    pub fn by_id(&self, name: &str) -> Option<&ClockSourceProfile> {
        self.profiles.iter().find(|p| p.profile == name)
    }
}

fn reject(reason: String) -> anyhow::Error {
    anyhow::anyhow!("GCLK0 resources: {reason}")
}

/// The pin-clock prototype flag has strict value semantics.
pub fn pin_clock0_enabled(value: Option<&str>) -> Result<bool> {
    match value {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => bail!("AGRV2K_PIN_CLOCK0 must be 0 or 1"),
    }
}

pub fn load_source_catalog(chipdb_root: &Path) -> Result<ClockCatalog> {
    load_source_catalog_for(chipdb_root, false)
}

/// Load an exact source catalog. Pin source admission requires the explicit prototype option.
pub fn load_source_catalog_for(chipdb_root: &Path, pin0: bool) -> Result<ClockCatalog> {
    let path = chipdb_root.join(if pin0 {
        PIN0_SOURCE_CATALOG_NAME
    } else {
        SOURCE_CATALOG_NAME
    });
    let raw =
        std::fs::read(&path).map_err(|e| reject(format!("cannot read {}: {e}", path.display())))?;
    let table = Table::parse(&String::from_utf8_lossy(&raw));
    if table.header != SOURCE_FIELDS {
        return Err(reject(format!("{} has wrong columns", path.display())));
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for (index, row) in table.rows().enumerate() {
        if row.len() != SOURCE_FIELDS.len() {
            return Err(reject(format!(
                "{} row {} is malformed",
                path.display(),
                index + 1
            )));
        }
        rows.push(row.values().map(str::to_string).collect());
    }
    let mut canonical = SOURCE_FIELDS.join(",");
    for row in &rows {
        canonical.push('\n');
        canonical.push_str(&row.join(","));
    }
    canonical.push('\n');
    let digest = crate::py::sha256_hex(canonical.as_bytes());
    if digest
        != if pin0 {
            PIN0_SOURCE_CATALOG_SHA256
        } else {
            EXPECTED_SOURCE_CATALOG_SHA256
        }
    {
        return Err(reject(
            "source catalog digest is not the reviewed N5.7A authority".into(),
        ));
    }
    let field = |row: &Vec<String>, name: &str| {
        row[SOURCE_FIELDS.iter().position(|f| *f == name).unwrap()].clone()
    };
    let mut names: Vec<String> = rows.iter().map(|r| field(r, "profile")).collect();
    names.sort();
    names.dedup();
    let count = if pin0 { 4 } else { 3 };
    if rows.len() != count || names.len() != count {
        bail!(reject(format!(
            "source catalog must contain exactly {count} unique profiles"
        )));
    }
    let expected = |profile: &str| -> Option<[&str; 5]> {
        match profile {
            "HSE_PLL_CLKIN_V1" => Some(["HSE_PLL", "GENERIC_IOB", "CLKIN", "O", "1"]),
            "MCU_BUS_DEFAULT_V1" => Some([
                "MCU_BUS",
                "MCU_BUS_CLOCK",
                "X10Y5_MCU_BUS_CLOCK",
                "CLK",
                "1",
            ]),
            "MCU_SYS_UNSUPPORTED_V1" => Some([
                "MCU_SYS",
                "MCU_SYS_CLOCK",
                "X10Y5_MCU_SYS_CLOCK",
                "CLK",
                "0",
            ]),
            "Q32_PIN21_BUF0_V1" if pin0 => Some([
                "PIN_BUFFER0",
                "AG32_PIN_CLKBUF0",
                "X22Y4_PIN_CLKBUF0",
                "CLK",
                "1",
            ]),
            _ => None,
        }
    };
    let mut profiles = Vec::new();
    for row in &rows {
        let profile = field(row, "profile");
        if [
            field(row, "schema"),
            field(row, "device"),
            field(row, "package"),
            field(row, "version"),
        ] != if pin0 && profile == "Q32_PIN21_BUF0_V1" {
            ["1", "AGRV2KQ32", "Q32", "1"]
        } else {
            ["1", "AGRV2KL48", "L48", "1"]
        } {
            return Err(reject(format!(
                "profile {profile} has wrong fixed identity"
            )));
        }
        let identity = [
            field(row, "source_class"),
            field(row, "cell_type"),
            field(row, "bel"),
            field(row, "port"),
            field(row, "admitted"),
        ];
        if expected(&profile).map(|e| e.map(str::to_string)) != Some(identity) {
            return Err(reject(format!(
                "profile {profile} has wrong endpoint/admission identity"
            )));
        }
        let (entry_src, entry_dst) = (field(row, "entry_src"), field(row, "entry_dst"));
        if entry_src.is_empty() != entry_dst.is_empty() {
            return Err(reject(format!(
                "profile {profile} has a partial entry edge"
            )));
        }
        let entry = (!entry_src.is_empty()).then(|| (entry_src.clone(), entry_dst.clone()));
        let root_wire = field(row, "root_wire");
        if let Some((src, dst)) = &entry
            && (*src != root_wire || dst != SPINE)
        {
            return Err(reject(format!(
                "profile {profile} entry does not terminate at GCLK0"
            )));
        }
        if entry.is_none() && root_wire != SPINE {
            return Err(reject(format!(
                "direct profile {profile} must root at GCLK0"
            )));
        }
        profiles.push(ClockSourceProfile {
            source_class: field(row, "source_class"),
            cell_type: field(row, "cell_type"),
            bel: field(row, "bel"),
            port: field(row, "port"),
            root_wire,
            entry_edge: entry,
            admitted: field(row, "admitted") == "1",
            rate_policy: field(row, "rate_policy"),
            profile,
        });
    }
    Ok(ClockCatalog { profiles, digest })
}

#[cfg(test)]
mod source_catalog_tests {
    use super::*;

    #[test]
    fn pin_source_catalog_is_opt_in() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/chipdb");
        let baseline = load_source_catalog(&root).unwrap();
        assert_eq!(baseline.profiles.len(), 3);
        let prototype = load_source_catalog_for(&root, true).unwrap();
        assert_eq!(prototype.profiles.len(), 4);
        assert!(prototype.by_id("Q32_PIN21_BUF0_V1").unwrap().admitted);
        assert_eq!(prototype.profiles.iter().filter(|p| p.admitted).count(), 3);
        assert!(!pin_clock0_enabled(None).unwrap());
        assert!(!pin_clock0_enabled(Some("0")).unwrap());
        assert!(pin_clock0_enabled(Some("1")).unwrap());
        for invalid in ["", "true", "2", "-1"] {
            assert!(pin_clock0_enabled(Some(invalid)).is_err());
        }
    }
}
