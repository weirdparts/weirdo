//! PLL divider encoding (`pll_emit.py`), the 164-byte configuration-chain preamble
//! (`preamble.py`) and the image CRC.

use crate::options::Options;
use anyhow::{Result, bail};

const PFD_MIN: f64 = 4.0;
const PFD_MAX: f64 = 30.0;
const VCO_MIN: f64 = 600.0;
const VCO_MAX: f64 = 1250.0;
const VCO_LOW: f64 = 300.0;

const PROFILE_RATIOS: [(i64, i64); 7] = [
    (100, 8),
    (25, 8),
    (100, 16),
    (50, 8),
    (10, 8),
    (60, 8),
    (100, 12),
];
const SILICON_QUALIFIED_HSE8: [i64; 40] = [
    4, 5, 6, 8, 12, 14, 15, 16, 20, 24, 30, 32, 36, 40, 45, 48, 55, 64, 70, 72, 75, 80, 84, 90, 96,
    110, 120, 125, 133, 140, 150, 160, 168, 177, 180, 199, 200, 220, 240, 248,
];
const GENERAL_RATIO_HSE_MHZ: i64 = 8;

/// `pll_emit.SUPPORTED_RATIOS`, in order.
pub fn supported_ratios() -> Vec<(i64, i64)> {
    let mut ratios: Vec<(i64, i64)> = Vec::new();
    for ratio in PROFILE_RATIOS
        .iter()
        .copied()
        .chain(SILICON_QUALIFIED_HSE8.iter().map(|&s| (s, 8)))
    {
        if !ratios.contains(&ratio) {
            ratios.push(ratio);
        }
    }
    ratios
}

/// `check_pll`'s result.
#[derive(Clone, Debug)]
pub struct Pll {
    pub vco: f64,
    pub pfd: f64,
    pub clkin_div: i64,
    pub clkfb_div: i64,
    pub clkout_div: [i64; 5],
    pub post_div: i64,
}

fn get_pll_vco(frequencies: &[f64; 6]) -> f64 {
    let mut phase_err = 1e9;
    let mut vco = 0.0;
    let mut vco_div = (VCO_LOW / frequencies[0]).trunc();
    loop {
        let v = vco_div * frequencies[0];
        vco_div += 1.0;
        if v < VCO_LOW {
            continue;
        }
        if v > VCO_MAX {
            break;
        }
        let mut freq_err = false;
        for &freq in &frequencies[1..] {
            if freq != 0.0 {
                let div = (v / freq + 0.5).trunc();
                if div == 0.0 || (freq - v / div).abs() / freq > 1e-5 {
                    freq_err = true;
                    break;
                }
            }
        }
        if freq_err {
            continue;
        }
        let err = 0.0;
        if err < phase_err {
            phase_err = err;
            vco = v;
        }
    }
    vco
}

pub fn check_pll(sysclk: i64, hse: i64) -> Result<Pll> {
    check_pll_with_core(sysclk, 0, hse)
}

/// The cores' clock (`AGRV2K_TIMING_MHZ`) when it is faster than `sysclk`, else
/// 0: PLL output 3 then divides the oscillator directly, so the oscillator must
/// be a multiple of both rates.
pub fn faster_core(sysclk: i64, options: &Options) -> i64 {
    let core = options
        .env_or("AGRV2K_TIMING_MHZ", "")
        .trim()
        .parse::<i64>()
        .unwrap_or(0);
    if core > sysclk { core } else { 0 }
}

/// `check_pll` with a second output, `core` MHz (0 for none), on PLL output 3.
pub fn check_pll_with_core(sysclk: i64, core: i64, hse: i64) -> Result<Pll> {
    let pllin = hse as f64;
    let mut frequencies = [pllin, sysclk as f64, core as f64, 0.0, 0.0, 0.0];
    let mut vco = 0.0;
    let mut clkin_div = 0i64;
    let start = (pllin / PFD_MIN).trunc() as i64;
    let stop = ((pllin - 1e-5) / PFD_MAX).trunc() as i64;
    let mut div = start;
    while div > stop {
        clkin_div = div;
        frequencies[0] = pllin / div as f64;
        vco = get_pll_vco(&frequencies);
        if vco != 0.0 {
            break;
        }
        div -= 1;
    }
    if vco == 0.0 {
        bail!("no VCO for {sysclk}/{hse}");
    }
    let clkfb_div = (vco * clkin_div as f64 / pllin + 0.5).trunc() as i64;
    let mut clkout_div = [0i64; 5];
    clkout_div[0] = (vco / sysclk as f64 + 0.5).trunc() as i64;
    if core > 0 {
        clkout_div[3] = (vco / core as f64 + 0.5).trunc() as i64;
    }
    Ok(Pll {
        vco,
        pfd: frequencies[0],
        clkin_div,
        clkfb_div,
        clkout_div,
        post_div: if vco < VCO_MIN { 1 } else { 0 },
    })
}

/// `get_pll_div`: `(divh, divl, trim, byp)`.
pub fn get_pll_div(div: i64) -> (i64, i64, i64, i64) {
    let divh = if div > 1 { (div >> 1) - 1 } else { 255 };
    let divl = if div > 1 { (div - divh) - 2 } else { 255 };
    let trim = if divh == divl { 0 } else { 1 };
    let byp = if div == 1 { 1 } else { 0 };
    (divh, divl, trim, byp)
}

const MAP: &[(&str, &[(usize, u8)])] = &[
    (
        "CLKOUT0_HIGH",
        &[(146, 7), (146, 6), (146, 5), (146, 4), (146, 3), (146, 2)],
    ),
    (
        "CLKOUT0_LOW",
        &[(144, 0), (145, 7), (145, 6), (145, 5), (145, 4), (145, 3)],
    ),
    ("CLKOUT0_TRIM", &[(145, 0)]),
    (
        "CLKFB_HIGH",
        &[
            (148, 5),
            (148, 4),
            (148, 3),
            (148, 2),
            (148, 1),
            (148, 0),
            (149, 7),
        ],
    ),
    (
        "CLKFB_LOW",
        &[
            (147, 6),
            (147, 5),
            (147, 4),
            (147, 3),
            (147, 2),
            (147, 1),
            (147, 0),
        ],
    ),
    ("CLKFB_TRIM", &[(148, 6)]),
    ("CLKIN_HIGH", &[(150, 3), (150, 2)]),
    ("CLKIN_LOW", &[(149, 4), (149, 3)]),
    ("CLKIN_TRIM", &[(150, 4)]),
];

fn evaluate_general_ratio(sysclk: i64, core: i64, hse: i64) -> Result<Pll> {
    let Ok(c) = check_pll_with_core(sysclk, core, hse) else {
        bail!(
            "no legal PLL solution for SYSCLK/HSE={sysclk}/{hse} MHz within the recovered search range \
             (PFD 4-30 MHz, VCO 300-1250 MHz)"
        );
    };
    for (label, div, (lo, hi)) in [
        ("CLKIN_DIV", c.clkin_div, (2, 8)),
        ("CLKFB_DIV", c.clkfb_div, (2, 256)),
        ("CLKOUT0_DIV", c.clkout_div[0], (2, 128)),
        (
            "CLKOUT3_DIV",
            if core > 0 { c.clkout_div[3] } else { 2 },
            (2, 128),
        ),
    ] {
        if div == 1 {
            bail!(
                "SYSCLK/HSE={sysclk}/{hse} MHz needs {label}=1 (BYP=1); bypass has no recovered config bit"
            );
        }
        if !(lo <= div && div <= hi) {
            bail!(
                "SYSCLK/HSE={sysclk}/{hse} MHz needs {label}={div}, outside the recovered legal range [{lo},{hi}]"
            );
        }
    }
    Ok(c)
}

pub fn require_supported_ratio(sysclk: i64, hse: i64, options: &Options) -> Result<()> {
    let core = faster_core(sysclk, options);
    let ratios = supported_ratios();
    if core == 0 && ratios.contains(&(sysclk, hse)) {
        return Ok(());
    }
    let model = !options.env_set("AGRV2K_NO_PLL_RATIO_MODEL");
    if hse == GENERAL_RATIO_HSE_MHZ && model {
        evaluate_general_ratio(sysclk, core, hse)?;
        return Ok(());
    }
    let supported = ratios
        .iter()
        .map(|(s, h)| format!("{s}/{h}"))
        .collect::<Vec<_>>()
        .join(", ");
    let note = if hse == GENERAL_RATIO_HSE_MHZ && !model {
        " (general HSE=8 ratio model disabled by AGRV2K_NO_PLL_RATIO_MODEL)"
    } else {
        ""
    };
    bail!(
        "unsupported PLL ratio SYSCLK/HSE={sysclk}/{hse} MHz{note}; supported byte-exact ratios: {supported}"
    )
}

/// `divider_fields`: values in `MAP` order.
pub fn divider_fields(sysclk: i64, core: i64, hse: i64) -> Result<([i64; 9], Pll)> {
    let c = check_pll_with_core(sysclk, core, hse)?;
    let c0 = get_pll_div(c.clkout_div[0]);
    let cf = get_pll_div(c.clkfb_div);
    let ci = get_pll_div(c.clkin_div);
    Ok(([c0.0, c0.1, c0.2, cf.0, cf.1, cf.2, ci.0, ci.1, ci.2], c))
}

/// `apply_fields`: atomically overwrite every mapped divider field.
pub fn apply_fields(raw: &mut [u8], fields: &[i64; 9]) -> Result<()> {
    let mut problems = Vec::new();
    for ((name, bits), &value) in MAP.iter().zip(fields) {
        if value < 0 {
            problems.push(format!("{name} has invalid value {value}"));
        } else if value >> bits.len() != 0 {
            problems.push(format!(
                "{name}={value} needs more than {} mapped bits",
                bits.len()
            ));
        }
    }
    if !problems.is_empty() {
        bail!("incomplete PLL encoding: {}", problems.join("; "));
    }
    for ((_, bits), &value) in MAP.iter().zip(fields) {
        for (i, &(byte, bit)) in bits.iter().enumerate() {
            let mask = 1u8 << bit;
            if (value >> i) & 1 != 0 {
                raw[byte] |= mask;
            } else {
                raw[byte] &= !mask;
            }
        }
    }
    Ok(())
}

pub fn apply_ratio(raw: &mut [u8], sysclk: i64, hse: i64, options: &Options) -> Result<()> {
    if raw.len() <= 152 {
        bail!("raw image is shorter than the PLL configuration fields");
    }
    require_supported_ratio(sysclk, hse, options)?;
    let (fields, pll) = divider_fields(sysclk, faster_core(sysclk, options), hse)?;
    apply_fields(raw, &fields)?;
    // A vendor pair differing only in VCO_POST_DIV changes exactly byte 152,
    // bit 2 (and the image CRC). Keep all other PLL control bits intact.
    raw[152] = (raw[152] & !0x04) | ((pll.post_div as u8) << 2);
    Ok(())
}

pub const PREAMBLE_LENGTH: usize = 164;

const IDLE_PROFILE_HEX: &str = "a20000200003412008020080200802008020080200802008020080200802008042a210842104010040100000080420802010820080200800001004010000100401084208042108421082010842080200802010820020080200802008020080200802008020080200802010842080420800000000a20000210000ee200000000000000000000000000000000000000000000000000000000000000000a20000000c2d7f20";
const CLOCK_DISTRIBUTION_100_8: [u8; 3] = [0x84, 0x20, 0x42];
const PLL_SOURCE_100_8_HEX: &str = "294000002000000000000001feff7fbfdfeff7fbfd0100524900000106a4";

pub fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// `preamble.IDLE_PROFILE`.
pub fn idle_profile() -> Vec<u8> {
    hex(IDLE_PROFILE_HEX)
}

/// `preamble.build`.
pub fn build_preamble(clocked: bool, sysclk: i64, hse: i64, options: &Options) -> Result<Vec<u8>> {
    let mut raw = idle_profile();
    if clocked {
        require_supported_ratio(sysclk, hse, options)?;
        raw[83..86].copy_from_slice(&CLOCK_DISTRIBUTION_100_8);
        raw[124..154].copy_from_slice(&hex(PLL_SOURCE_100_8_HEX));
        if (sysclk, hse) != (100, 8) || faster_core(sysclk, options) > 0 {
            apply_ratio(&mut raw, sysclk, hse, options)?;
        }
    }
    if crate::emit::device::uses_large_package_pads(options.env_or("AGRV2K_DEVICE", "")) {
        let pad_cells = crate::q32::tables::NEUTRAL_PAD_CELLS;
        raw[..pad_cells.len()].copy_from_slice(pad_cells);
    }
    Ok(raw)
}

/// `preamble.apply`: replace the whole preamble atomically.
pub fn apply_preamble(
    raw: &mut [u8],
    clocked: bool,
    sysclk: i64,
    hse: i64,
    options: &Options,
) -> Result<Vec<u8>> {
    if raw.len() < PREAMBLE_LENGTH {
        bail!("raw image is shorter than the 164-byte preamble");
    }
    let generated = build_preamble(clocked, sysclk, hse, options)?;
    raw[..PREAMBLE_LENGTH].copy_from_slice(&generated);
    Ok(generated)
}

/// CRC-32/BZIP2.
pub fn crc32_bzip2(data: &[u8], polynomial: u32) -> u32 {
    let mut value: u32 = 0xFFFF_FFFF;
    for &byte in data {
        value ^= u32::from(byte) << 24;
        for _ in 0..8 {
            value = if value & 0x8000_0000 != 0 {
                (value << 1) ^ polynomial
            } else {
                value << 1
            };
        }
    }
    value ^ 0xFFFF_FFFF
}
