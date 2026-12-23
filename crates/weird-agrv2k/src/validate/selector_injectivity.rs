//! Load-time injectivity guards for the selector tables (`selector_injectivity.py`): every
//! violation in the shipped chipdb must be an enumerated known defect.

use crate::csv::Table;
use anyhow::{Result, bail};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

static WIRE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_([A-Za-z]+)(\d+)$").unwrap());
static BOUNDARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(BBMUX[A-Z]+)0*([0-9]+)$").unwrap());
static RMUX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^RMUX0*([0-9]+)$").unwrap());
static RESOURCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z]+)0*([0-9]+)$").unwrap());
static PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\d+),(\d+)\]").unwrap());
static CFG_GROUP_BASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+$").unwrap());

const KNOWN_SIGNATURES: [&str; 4] = [
    "duplicate-codeword|bram_site_read_pip_cfg.csv+corridor merge|X14Y12_RMUX49/fabric/CFG_RMUX8|12;19|X14Y11_RMUX37,X14Y8_RMUX85",
    "family-collision|bbmuxe_fanin.csv|BBMUXE|(0, 4)|RMUX25,RMUX49",
    "family-collision|bbmuxe_fanin.csv|BBMUXE|(2, 6)|RMUX20,RMUX92",
    "fanin-membership|bbmuxe_fanin.csv|BBMUXE|-|RMUX25,RMUX92",
];
const ALIAS_MEMBERS: [&str; 2] = ["X22Y7_InputMUX100", "X22Y7_InputMUX101"];

#[derive(Clone, Debug)]
pub struct Violation {
    pub kind: String,
    pub table: String,
    pub destination: String,
    pub codeword: String,
    pub sources: Vec<String>,
    pub rows: Vec<String>,
}

impl Violation {
    pub fn signature(&self) -> String {
        let mut sources = self.sources.clone();
        sources.sort();
        format!(
            "{}|{}|{}|{}|{}",
            self.kind,
            self.table,
            self.destination,
            self.codeword,
            sources.join(",")
        )
    }

    fn describe(&self) -> String {
        let mut sources = self.sources.clone();
        sources.sort();
        format!(
            "{}\n      {} at {}: codeword {} shared by {}\n      rows: {}",
            self.kind,
            self.table,
            self.destination,
            self.codeword,
            sources.join(", "),
            self.rows.join(", ")
        )
    }
}

fn violation(
    kind: &str,
    table: &str,
    destination: String,
    codeword: String,
    sources: Vec<String>,
    rows: Vec<String>,
) -> Violation {
    Violation {
        kind: kind.into(),
        table: table.into(),
        destination,
        codeword,
        sources,
        rows,
    }
}

/// `(destination, source, codeword, origin)`.
type InstanceRow = (String, String, String, String);

fn check_instance_injectivity(rows: &[InstanceRow], table: &str) -> Vec<Violation> {
    let mut per: indexmap::IndexMap<&str, indexmap::IndexMap<&str, BTreeMap<&str, &str>>> =
        Default::default();
    for (destination, source, codeword, origin) in rows {
        per.entry(destination)
            .or_default()
            .entry(codeword)
            .or_default()
            .insert(source, origin);
    }
    let mut out = Vec::new();
    for (destination, words) in per {
        for (codeword, sources) in words {
            if sources.len() > 1 {
                if sources.keys().all(|s| ALIAS_MEMBERS.contains(s)) {
                    continue;
                }
                out.push(violation(
                    "duplicate-codeword",
                    table,
                    destination.to_string(),
                    codeword.to_string(),
                    sources.keys().map(|s| s.to_string()).collect(),
                    sources.values().map(|s| s.to_string()).collect(),
                ));
            }
        }
    }
    out
}

fn check_instance_functionality(rows: &[InstanceRow], table: &str) -> Vec<Violation> {
    let mut per: indexmap::IndexMap<(&str, &str), BTreeMap<&str, Vec<&str>>> = Default::default();
    for (destination, source, codeword, origin) in rows {
        per.entry((destination, source))
            .or_default()
            .entry(codeword)
            .or_default()
            .push(origin);
    }
    let mut out = Vec::new();
    for ((destination, source), words) in per {
        if words.len() > 1 {
            let mut origins: Vec<String> =
                words.values().flatten().map(|o| o.to_string()).collect();
            origins.sort();
            out.push(violation(
                "ambiguous-codeword",
                table,
                destination.to_string(),
                words.keys().copied().collect::<Vec<_>>().join(" vs "),
                vec![source.to_string()],
                origins,
            ));
        }
    }
    out
}

fn relabel_to_first_file(mut v: Violation) -> Violation {
    let files: BTreeSet<&str> = v
        .rows
        .iter()
        .map(|o| o.split(':').next().unwrap())
        .collect();
    if files.is_empty() {
        return v;
    }
    let first = *files.iter().next().unwrap();
    v.table = if files.len() == 1 {
        first.to_string()
    } else {
        format!("{first}+corridor merge")
    };
    v
}

fn rmux_list(sources: &BTreeSet<i64>) -> Vec<String> {
    sources.iter().map(|s| format!("RMUX{s:02}")).collect()
}

/// `(family, source) -> (lo, hi)`.
type Law = BTreeMap<(String, i64), (i64, i64)>;

fn check_family_injectivity(table_map: &Law, table: &str) -> Vec<Violation> {
    let mut reverse: BTreeMap<(&str, (i64, i64)), BTreeSet<i64>> = BTreeMap::new();
    for ((family, source), codeword) in table_map {
        reverse
            .entry((family, *codeword))
            .or_default()
            .insert(*source);
    }
    reverse
        .into_iter()
        .filter(|(_, sources)| sources.len() > 1)
        .map(|((family, (lo, hi)), sources)| {
            violation(
                "family-collision",
                table,
                family.to_string(),
                format!("({lo}, {hi})"),
                rmux_list(&sources),
                vec![],
            )
        })
        .collect()
}

fn check_fanin_membership(
    table_map: &Law,
    fanin: &BTreeMap<String, BTreeSet<i64>>,
    table: &str,
) -> Vec<Violation> {
    let mut misfiled: BTreeMap<(String, Vec<String>), BTreeSet<i64>> = BTreeMap::new();
    for (family, source) in table_map.keys() {
        if fanin.get(family).is_some_and(|f| f.contains(source)) {
            continue;
        }
        let mut elsewhere: Vec<String> = fanin
            .iter()
            .filter(|(_, f)| f.contains(source))
            .map(|(name, _)| name.clone())
            .collect();
        if elsewhere.is_empty() {
            elsewhere.push("nowhere".into());
        }
        misfiled
            .entry((family.clone(), elsewhere))
            .or_default()
            .insert(*source);
    }
    misfiled
        .into_iter()
        .map(|((family, elsewhere), sources)| {
            violation(
                "fanin-membership",
                table,
                family,
                "-".into(),
                rmux_list(&sources),
                vec![format!("belongs to {}", elsewhere.join("/"))],
            )
        })
        .collect()
}

fn read_table(path: &Path) -> Result<Table> {
    let raw = std::fs::read(path)?;
    Ok(Table::parse(&String::from_utf8(raw)?))
}

/// RMUX -> BBMUX* rows of `rrg_edges_full.csv`, prefiltered by raw scan.
fn rrg_boundary_rows(rrg: Option<&str>) -> Result<Option<Table>> {
    let Some(raw) = rrg else { return Ok(None) };
    let mut lines = raw.split_inclusive('\n');
    let mut text = lines.next().unwrap_or("").to_string();
    for line in lines {
        if line.contains("BBMUX") {
            text.push_str(line);
        }
    }
    Ok(Some(Table::parse(&text)))
}

fn boundary_codeword_law(rows: &Table) -> Law {
    let mut law = Law::new();
    for row in rows.rows() {
        let family = BOUNDARY.captures(row.s("dst_res"));
        let source = RMUX.captures(row.s("src_res"));
        let pair = PAIR.captures(row.get("cfg").unwrap_or(""));
        if let (Some(family), Some(source), Some(pair)) = (family, source, pair) {
            law.insert(
                (family[1].to_string(), source[1].parse().unwrap_or(0)),
                (pair[1].parse().unwrap_or(0), pair[2].parse().unwrap_or(0)),
            );
        }
    }
    law
}

const RMUX_PER_TILE: i64 = 96;
const BBMUXS_OFFSET: i64 = 24;

pub fn boundary_fanin(rrg: Option<&str>) -> Result<BTreeMap<String, BTreeSet<i64>>> {
    let Some(rows) = rrg_boundary_rows(rrg)? else {
        return Ok(BTreeMap::new());
    };
    let mut fanin: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for row in rows.rows() {
        if let (Some(family), Some(source)) = (
            BOUNDARY.captures(row.s("dst_res")),
            RMUX.captures(row.s("src_res")),
        ) {
            fanin
                .entry(family[1].to_string())
                .or_default()
                .insert(source[1].parse().unwrap_or(0));
        }
    }
    if fanin.is_empty() {
        return Ok(fanin);
    }
    let law = boundary_codeword_law(&rows);
    let Some(east) = fanin.get("BBMUXE").filter(|e| e.len() == 12) else {
        return Ok(fanin);
    };
    let derived: BTreeSet<i64> = east
        .iter()
        .map(|i| (i - BBMUXS_OFFSET).rem_euclid(RMUX_PER_TILE))
        .collect();
    for ((family, source), codeword) in &law {
        if family != "BBMUXS" {
            continue;
        }
        if !derived.contains(source) {
            return Ok(fanin);
        }
        let east_source = (source + BBMUXS_OFFSET).rem_euclid(RMUX_PER_TILE);
        if law
            .get(&("BBMUXE".to_string(), east_source))
            .is_some_and(|c| c != codeword)
        {
            return Ok(fanin);
        }
    }
    fanin.entry("BBMUXS".into()).or_default().extend(derived);
    Ok(fanin)
}

fn tile_classes(rrg: Option<&str>) -> Result<HashMap<(i64, i64), String>> {
    let mut classes = HashMap::new();
    let Some(raw) = rrg else { return Ok(classes) };
    let mut lines = raw.split('\n');
    let header = lines.next().unwrap_or("").trim_end_matches('\r');
    // Fast path for the shipped column order, whose leading fields are never quoted.
    if header.starts_with("src_tile,src_x,src_y,src_res,dst_tile,dst_x,dst_y,") {
        let mut fast = true;
        let mut borrowed: HashMap<(i64, i64), &str> = HashMap::new();
        let int = |text: &str| text.parse::<i64>().or_else(|_| crate::py::int(text));
        for line in lines {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let mut fields = line.splitn(8, ',');
            let parts: [&str; 7] = std::array::from_fn(|_| fields.next().unwrap_or("\""));
            if parts.iter().any(|p| p.contains('"')) {
                fast = false;
                break;
            }
            borrowed.insert((int(parts[1])?, int(parts[2])?), parts[0]);
            borrowed.insert((int(parts[5])?, int(parts[6])?), parts[4]);
        }
        if fast {
            return Ok(borrowed
                .into_iter()
                .map(|(k, v)| (k, v.to_string()))
                .collect());
        }
        classes.clear();
    }
    let table = Table::parse(raw);
    for row in table.rows() {
        let int = |name: &str| crate::py::int(row.s(name));
        classes.insert(
            (int("src_x")?, int("src_y")?),
            row.s("src_tile").to_string(),
        );
        classes.insert(
            (int("dst_x")?, int("dst_y")?),
            row.s("dst_tile").to_string(),
        );
    }
    Ok(classes)
}

fn header_columns(path: &Path) -> Option<BTreeSet<String>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    let text = String::from_utf8_lossy(&line);
    let first = crate::csv::parse_records(text.trim_end_matches(['\r', '\n']));
    Some(
        first
            .into_iter()
            .next()
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.trim().to_string())
            .collect(),
    )
}

/// Every CSV carrying selector rows, chosen by shape, not by filename.
pub fn selector_tables(chipdb_root: &Path, columns: &[&str]) -> Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(chipdb_root)?
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".csv"))
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .filter(|name| {
            header_columns(&chipdb_root.join(name))
                .is_some_and(|h| columns.iter().all(|c| h.contains(*c)))
        })
        .collect())
}

struct PipRow {
    file: String,
    line: usize,
    malformed: bool,
    origin: String,
    src: String,
    dst: String,
    src_xy: (i64, i64),
    dst_xy: (i64, i64),
    src_res: (String, i64),
    dst_res: (String, i64),
    cell_table: String,
    cfg_group: String,
    clear: String,
    set: String,
}

fn pip_cfg_rows(chipdb_root: &Path) -> Result<Vec<PipRow>> {
    let mut parsed = Vec::new();
    for filename in selector_tables(chipdb_root, &["src_wire", "dst_wire", "set_selectors"])? {
        let path = chipdb_root.join(&filename);
        let table = read_table(&path)?;
        for (offset, row) in table.rows().enumerate() {
            let line = offset + 2;
            if row.len() != table.header.len() {
                parsed.push(PipRow {
                    file: filename.clone(),
                    line,
                    malformed: true,
                    origin: String::new(),
                    src: String::new(),
                    dst: String::new(),
                    src_xy: (0, 0),
                    dst_xy: (0, 0),
                    src_res: Default::default(),
                    dst_res: Default::default(),
                    cell_table: String::new(),
                    cfg_group: String::new(),
                    clear: String::new(),
                    set: String::new(),
                });
                continue;
            }
            if row.s("set_selectors").is_empty() || row.s("dst_wire").is_empty() {
                continue;
            }
            let (Some(source), Some(destination)) = (
                WIRE.captures(row.s("src_wire")),
                WIRE.captures(row.s("dst_wire")),
            ) else {
                continue;
            };
            let int = |text: &str| text.parse::<i64>().unwrap_or(0);
            parsed.push(PipRow {
                file: filename.clone(),
                line,
                malformed: false,
                origin: format!("{filename}:{line}"),
                src: row.s("src_wire").to_string(),
                dst: row.s("dst_wire").to_string(),
                src_xy: (int(&source[1]), int(&source[2])),
                dst_xy: (int(&destination[1]), int(&destination[2])),
                src_res: (source[3].to_string(), int(&source[4])),
                dst_res: (destination[3].to_string(), int(&destination[4])),
                cell_table: row.get("cell_table").unwrap_or("").to_string(),
                cfg_group: row.get("cfg_group").unwrap_or("").to_string(),
                clear: row.get("clear_selectors").unwrap_or("").to_string(),
                set: row.s("set_selectors").to_string(),
            });
        }
    }
    Ok(parsed)
}

fn exit_pair_rows(chipdb_root: &Path) -> Result<(Vec<InstanceRow>, Vec<Violation>)> {
    let columns = [
        "edge_x",
        "edge_y",
        "edge_res",
        "selectors",
        "src_res",
        "src_x",
        "src_y",
    ];
    let mut rows = Vec::new();
    let mut seen: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut overwrites = Vec::new();
    for filename in selector_tables(chipdb_root, &columns)? {
        let table = read_table(&chipdb_root.join(&filename))?;
        for (offset, row) in table.rows().enumerate() {
            let (Some(edge), Some(source)) = (
                BOUNDARY.captures(row.s("edge_res")),
                RESOURCE.captures(row.s("src_res")),
            ) else {
                continue;
            };
            let destination = format!(
                "X{}Y{}_{}{:02}",
                row.s("edge_x"),
                row.s("edge_y"),
                &edge[1],
                edge[2].parse::<i64>().unwrap_or(0)
            );
            let src = format!(
                "X{}Y{}_{}{:02}",
                row.s("src_x"),
                row.s("src_y"),
                &source[1],
                source[2].parse::<i64>().unwrap_or(0)
            );
            let origin = format!("{filename}:{}", offset + 2);
            let selectors = row.s("selectors").to_string();
            rows.push((
                destination.clone(),
                src.clone(),
                selectors.clone(),
                origin.clone(),
            ));
            let key = (destination.clone(), src.clone());
            if let Some((previous, previous_origin)) = seen.get(&key)
                && *previous != selectors
            {
                overwrites.push(violation(
                    "silent-overwrite",
                    "exit-pair tables",
                    destination,
                    format!("{previous} then {selectors}"),
                    vec![src],
                    vec![previous_origin.clone(), origin.clone()],
                ));
            }
            seen.insert(key, (selectors, origin));
        }
    }
    Ok((rows, overwrites))
}

/// Every invariant violation in the shipped selector tables.
pub fn audit(chipdb_root: &Path) -> Result<Vec<Violation>> {
    let mut violations = Vec::new();
    let every = pip_cfg_rows(chipdb_root)?;
    let mut broken: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for row in every.iter().filter(|r| r.malformed) {
        broken.entry(&row.file).or_default().push(row.line);
    }
    for (filename, lines) in broken {
        violations.push(violation(
            "malformed-row",
            filename,
            "row width != header width".into(),
            "-".into(),
            vec!["-".into()],
            lines
                .iter()
                .map(|line| format!("{filename}:{line}"))
                .collect(),
        ));
    }
    let rows: Vec<&PipRow> = every.iter().filter(|r| !r.malformed).collect();
    let destination_key =
        |row: &PipRow| format!("{}/{}/{}", row.dst, row.cell_table, row.cfg_group);
    let merged: Vec<InstanceRow> = rows
        .iter()
        .map(|row| {
            (
                destination_key(row),
                row.src.clone(),
                row.set.clone(),
                row.origin.clone(),
            )
        })
        .collect();
    let label = "*_pip_cfg.csv (merged corridor view)";
    for v in check_instance_injectivity(&merged, label)
        .into_iter()
        .chain(check_instance_functionality(&merged, label))
    {
        violations.push(relabel_to_first_file(v));
    }
    let mut per_mask: BTreeMap<String, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
    for row in &rows {
        per_mask
            .entry(destination_key(row))
            .or_default()
            .entry(&row.clear)
            .or_default()
            .push(&row.origin);
    }
    for (destination, masks) in per_mask {
        if masks.len() > 1 {
            let mut origins: Vec<String> =
                masks.values().flatten().map(|o| o.to_string()).collect();
            origins.sort();
            violations.push(violation(
                "inconsistent-group-mask",
                "*_pip_cfg.csv",
                destination,
                masks.keys().copied().collect::<Vec<_>>().join(" vs "),
                vec!["-".into()],
                origins,
            ));
        }
    }
    let rrg_path = chipdb_root.join("rrg_edges_full.csv");
    let rrg = if rrg_path.exists() {
        Some(String::from_utf8(std::fs::read(&rrg_path)?)?)
    } else {
        None
    };
    let classes = tile_classes(rrg.as_deref())?;
    let mut law: indexmap::IndexMap<String, BTreeMap<Vec<i64>, Vec<&str>>> = Default::default();
    for row in &rows {
        let ints = |text: &str| -> Result<Vec<i64>> {
            text.split(';')
                .filter(|v| !v.is_empty())
                .map(crate::py::int)
                .collect()
        };
        let clears = ints(&row.clear)?;
        let sets = ints(&row.set)?;
        let base = clears.iter().copied().min().unwrap_or(0);
        let key = format!(
            "({:?}, {:?}, ({}, {}), {:?}, {:?}, {:?})",
            row.dst_res,
            row.src_res,
            row.src_xy.0 - row.dst_xy.0,
            row.src_xy.1 - row.dst_xy.1,
            classes.get(&row.dst_xy).map(String::as_str).unwrap_or("?"),
            row.cell_table,
            CFG_GROUP_BASE.replace(&row.cfg_group, "").into_owned()
        );
        law.entry(key)
            .or_default()
            .entry(sets.iter().map(|s| s - base).collect())
            .or_default()
            .push(&row.origin);
    }
    for (key, words) in law {
        if words.len() > 1 {
            let mut origins: Vec<String> =
                words.values().flatten().map(|o| o.to_string()).collect();
            origins.sort();
            let mut texts: Vec<String> = words.keys().map(|w| format!("{w:?}")).collect();
            texts.sort();
            violations.push(violation(
                "source-law",
                "*_pip_cfg.csv (source law)",
                key.clone(),
                texts.join(" vs "),
                vec![key],
                origins,
            ));
        }
    }
    let (exit_rows, overwrites) = exit_pair_rows(chipdb_root)?;
    let label = "exit-pair tables (merged)";
    violations.extend(check_instance_injectivity(&exit_rows, label));
    violations.extend(check_instance_functionality(&exit_rows, label));
    violations.extend(overwrites);
    let fanin = boundary_fanin(rrg.as_deref())?;
    let fanin_path = chipdb_root.join("bbmuxe_fanin.csv");
    if fanin_path.exists() && !fanin.is_empty() {
        let mut shipped = Law::new();
        for row in read_table(&fanin_path)?.rows() {
            if let Some(source) = RMUX.captures(row.s("feeder_res")) {
                shipped.insert(
                    ("BBMUXE".into(), source[1].parse().unwrap_or(0)),
                    (crate::py::int(row.s("lo"))?, crate::py::int(row.s("hi"))?),
                );
            }
        }
        violations.extend(check_family_injectivity(&shipped, "bbmuxe_fanin.csv"));
        violations.extend(check_fanin_membership(&shipped, &fanin, "bbmuxe_fanin.csv"));
    }
    Ok(violations)
}

/// Fail closed unless every selector-table violation is a known defect.
pub fn enforce(chipdb_root: &Path) -> Result<Vec<String>> {
    enforce_audited(&audit(chipdb_root)?)
}

/// `enforce` over an already computed `audit`.
pub fn enforce_audited(violations: &[Violation]) -> Result<Vec<String>> {
    let unknown: Vec<&Violation> = violations
        .iter()
        .filter(|v| !KNOWN_SIGNATURES.contains(&v.signature().as_str()))
        .collect();
    if !unknown.is_empty() {
        bail!(
            "selector table invariant violated -- a codeword here selects a DIFFERENT mux input and would \
             config-accept silently:\n  {}\n\nFix the data.  Adding a signature to \
             selector_injectivity::KNOWN_DEFECTS is only allowed together with a refusal that \
             keeps the ambiguous codeword out of every bitstream.",
            unknown
                .iter()
                .map(|v| v.describe())
                .collect::<Vec<_>>()
                .join("\n  ")
        );
    }
    Ok(violations.iter().map(Violation::signature).collect())
}

/// `ambiguous_exact_pips`: `{(src_wire, dst_wire): reason}` whose exact codeword must be refused.
/// `violations` is `audit(chipdb_root)`.
pub fn ambiguous_exact_pips(
    chipdb_root: &Path,
    violations: &[Violation],
) -> Result<BTreeMap<(String, String), String>> {
    let witnessed = path_table_hops(chipdb_root)?;
    let mut refused = BTreeMap::new();
    for violation in violations.iter().filter(|v| v.kind == "duplicate-codeword") {
        let mut pips = Vec::new();
        for origin in &violation.rows {
            let (filename, line) = origin.split_once(':').unwrap_or((origin.as_str(), ""));
            if let Some(pip) = row_pip(chipdb_root, filename, crate::py::int(line)?)? {
                pips.push(pip);
            }
        }
        let backed: Vec<&(String, String)> =
            pips.iter().filter(|pip| witnessed.contains(*pip)).collect();
        let keep = if backed.len() == 1 {
            Some(backed[0].clone())
        } else {
            None
        };
        for pip in &pips {
            if Some(pip) == keep.as_ref() {
                continue;
            }
            let why = if let Some(keep) = &keep {
                format!("{} is the only member corroborated by a path table", keep.0)
            } else if !backed.is_empty() {
                format!(
                    "{} members are corroborated by a path table, so nothing arbitrates which one owns the codeword",
                    backed.len()
                )
            } else {
                "no member is corroborated by any path table, so nothing arbitrates which one owns the codeword"
                    .to_string()
            };
            let others: Vec<&str> = violation
                .sources
                .iter()
                .map(String::as_str)
                .filter(|s| *s != pip.0)
                .collect();
            let others = if others.is_empty() {
                "another source".to_string()
            } else {
                others.join(", ")
            };
            refused.insert(
                pip.clone(),
                format!(
                    "codeword {} at {} is shared with {}; {}",
                    violation.codeword, violation.destination, others, why
                ),
            );
        }
    }
    Ok(refused)
}

fn row_pip(chipdb_root: &Path, filename: &str, line: i64) -> Result<Option<(String, String)>> {
    let path = chipdb_root.join(filename);
    if !path.exists() {
        return Ok(None);
    }
    let table = crate::csv::Table::read(&path)?;
    for (index, row) in table.rows().enumerate() {
        if index as i64 + 2 == line {
            return Ok(Some((
                row.req("src_wire")?.to_string(),
                row.req("dst_wire")?.to_string(),
            )));
        }
    }
    Ok(None)
}

fn path_table_hops(chipdb_root: &Path) -> Result<std::collections::HashSet<(String, String)>> {
    let mut names: Vec<String> = std::fs::read_dir(chipdb_root)?
        .filter_map(|entry| entry.ok().and_then(|e| e.file_name().into_string().ok()))
        .filter(|name| name.ends_with("_path.csv") || name.ends_with("_paths.csv"))
        .collect();
    names.sort();
    let mut hops = std::collections::HashSet::new();
    for name in names {
        let table = crate::csv::Table::read(&chipdb_root.join(&name))?;
        for row in table.rows() {
            if let (Some(src), Some(dst)) = (row.get("src_wire"), row.get("dst_wire"))
                && !src.is_empty()
                && !dst.is_empty()
            {
                hops.insert((src.to_string(), dst.to_string()));
            }
        }
    }
    Ok(hops)
}
