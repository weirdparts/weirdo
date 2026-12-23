//! Slice D: `agrv2k.cc` lines 5316-8000. BRAM port-B corridor locking, the left
//! pad link and output drivers, UART/SPI/I2C corridors, left OE quads, left
//! link inputs, input pin consumers.

use super::*;
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::device::{BelId, Loc, PipId, PortType, WireId};
use crate::generic_cells::{create_generic_cell, int_or_default};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};

/// A saved path: (source wire name, destination wire name) per pip.
type EdgePath = Vec<(String, String)>;

/// `std::ifstream f(dir + "/" + file)` read with `std::getline`: every line
/// after the header, one trailing `\r` removed. `None` is `!f.good()`.
fn data_lines(dir: &str, file: &str) -> Option<Vec<String>> {
    let bytes = std::fs::read(format!("{dir}/{file}")).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(
        text.split_terminator('\n')
            .skip(1)
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect(),
    )
}

/// `while (std::getline(row, field, ','))`: the fields of a line; a trailing
/// empty field is never read.
fn split_fields(line: &str) -> Vec<String> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut f: Vec<String> = line.split(',').map(str::to_string).collect();
    if f.last().is_some_and(String::is_empty) {
        f.pop();
    }
    f
}

/// `sscanf(s, "<prefix>%d", &v) == 1`.
fn scan_int_after(s: &str, prefix: &str) -> Option<i32> {
    let mut sc = Scan::new(s);
    sc.lit(prefix)?;
    sc.int()
}

/// `sscanf(s, "X%dY%d_", &x, &y) == 2`: the trailing literal does not count.
fn scan_tile_xy(s: &str) -> Option<(i32, i32)> {
    let mut sc = Scan::new(s);
    sc.lit("X")?;
    let x = sc.int()?;
    sc.lit("Y")?;
    let y = sc.int()?;
    Some((x, y))
}

/// `p.size() == 4 && p[0] == 'I' && p[1] == '[' && p[3] == ']' ? p[2] - '0' : -1`.
fn lut_pin_index(p: &str) -> i32 {
    let b = p.as_bytes();
    if b.len() == 4 && b[0] == b'I' && b[1] == b'[' && b[3] == b']' {
        b[2] as i32 - b'0' as i32
    } else {
        -1
    }
}

/// `(v >> s) & 1` with x86 shift-count wrap for out-of-range counts.
fn bit(v: u64, s: i32) -> u64 {
    v.wrapping_shr(s as u32) & 1
}

/// `1 << s` (as `int`) with x86 shift-count wrap.
fn ibit(s: i32) -> i32 {
    1i32.wrapping_shl(s as u32)
}

/// All bels, in `getBels()` order.
fn all_bels(ctx: &Ctx) -> impl Iterator<Item = BelId> + use<> {
    (0..ctx.dev.bels.len() as u32).map(BelId)
}

/// `name.find(prefix) == 0`.
fn starts(name: &str, prefix: &str) -> bool {
    name.starts_with(prefix)
}

/// The first user of a net, `*net->users.begin()`.
fn first_user(ctx: &Ctx, net: NetIdx) -> Option<PortRef> {
    ctx.net(net).users.iter().next().map(|(_, u)| *u)
}

/// `std::make_unique<NetInfo>(ctx->id(name))`.
fn new_net(ctx: &mut Ctx, name: &str) -> NetIdx {
    let id = ctx.id(name);
    ctx.new_detached_net(id)
}

/// Claim `wire` for `net` in a mandatory map; the conflicting prior owner.
fn claim_wire(map: &mut HashMap<WireId, NetIdx>, wire: WireId, net: NetIdx) -> Option<NetIdx> {
    match map.entry(wire) {
        Entry::Occupied(e) => (*e.get() != net).then_some(*e.get()),
        Entry::Vacant(v) => {
            v.insert(net);
            None
        }
    }
}

/// Breadth-first search over an exact saved tree from `source` to `target`,
/// taking only edges `avail` admits; the pips in path order.
fn exact_tree_route(
    adjacency: &HashMap<String, Vec<(String, PipId)>>,
    source: &str,
    target: &str,
    avail: impl Fn(PipId) -> bool,
) -> Option<Vec<PipId>> {
    let mut queue = vec![source.to_string()];
    let mut previous: HashMap<String, (String, PipId)> = HashMap::new();
    previous.insert(source.to_string(), (String::new(), PipId::NONE));
    let mut head = 0;
    while head < queue.len() && !previous.contains_key(target) {
        if let Some(steps) = adjacency.get(&queue[head]) {
            for (to, pip) in steps {
                if previous.contains_key(to) || !avail(*pip) {
                    continue;
                }
                previous.insert(to.clone(), (queue[head].clone(), *pip));
                queue.push(to.clone());
            }
        }
        head += 1;
    }
    previous.get(target)?;
    let mut route = Vec::new();
    let mut cursor = target.to_string();
    while cursor != source {
        let (prev, pip) = previous[&cursor].clone();
        route.push(pip);
        cursor = prev;
    }
    route.reverse();
    Some(route)
}

mod bram;
pub use bram::*;
mod outputs;
pub use outputs::*;
mod peripherals;
pub use peripherals::*;
mod output_enable;
pub use output_enable::*;
mod link_inputs;
pub use link_inputs::*;
mod inputs;
pub use inputs::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn getline_field_split() {
        assert!(split_fields("").is_empty());
        assert_eq!(split_fields(","), vec![""]);
        assert_eq!(split_fields("a,b,"), vec!["a", "b"]);
        assert_eq!(split_fields("a,,b"), vec!["a", "", "b"]);
        assert_eq!(split_fields("1,X0Y4_A,"), vec!["1", "X0Y4_A"]);
    }

    #[test]
    fn sscanf_shapes() {
        assert_eq!(scan_int_after("AddressA[7]", "AddressA["), Some(7));
        assert_eq!(scan_int_after("AddressB[12]", "AddressA["), None);
        assert_eq!(scan_int_after("X0Y4_IOMUX03", "X0Y4_IOMUX"), Some(3));
        // The trailing `_` literal does not count toward sscanf's 2.
        assert_eq!(scan_tile_xy("X14Y4_RMUX20"), Some((14, 4)));
        assert_eq!(scan_tile_xy("X14Y4"), Some((14, 4)));
        assert_eq!(scan_tile_xy("GCLK0"), None);
        assert_eq!(lut_pin_index("I[2]"), 2);
        assert_eq!(lut_pin_index("I[10]"), -1);
        assert_eq!(lut_pin_index("CLK"), -1);
    }

    #[test]
    fn link_input_luts() {
        assert_eq!(identity_lut_init(0, 16), 0xaaaa);
        assert_eq!(identity_lut_init(3, 16), 0xff00);
        assert_eq!(xor_lut_init(0, 1), 0x6666);
        assert_eq!(xor_lut_init(2, 3), 0x0ff0);
        // I0 ^ I1 composes; I0 & I1 does not.
        assert!(xor_composable(0x6666, 0, 1));
        assert!(!xor_composable(0x8888, 0, 1));
        // (I0 ^ I1) ^ I2 with the pair folded onto I0 leaves I0 ^ I2.
        assert!(xor_composable(0x9696, 0, 1));
        assert_eq!(drop_lut_input(0x9696, 1), 0x5a5a);
        assert_eq!(drop_lut_input(0x6666, 1), 0xaaaa);
    }

    #[test]
    fn permuted_input_init() {
        // Moving an I0 pass-through onto I1 makes it an I1 pass-through.
        assert_eq!(swap_lut_inputs(0xaaaa, 0, 1), 0xcccc);
        assert_eq!(swap_lut_inputs(0xaaaa, 0, 3), 0xff00);
        // Symmetric functions are unchanged; a swap is an involution.
        assert_eq!(swap_lut_inputs(0x6666, 0, 1), 0x6666);
        for init in [0x1234u64, 0xbeef, 0x00f1] {
            assert_eq!(swap_lut_inputs(swap_lut_inputs(init, 1, 3), 1, 3), init);
        }
    }

    #[test]
    fn input_sync_corridors() {
        let at = |z| Loc::new(19, 12, z);
        assert_eq!(input_sync_corridor(at(2), at(4)).len(), 5);
        assert_eq!(input_sync_corridor(at(6), at(8))[0], "X19Y12_OMUX20");
        assert_eq!(
            input_sync_corridor(at(10), at(12)).last(),
            Some(&"X19Y12_IMUX51")
        );
        assert!(input_sync_corridor(at(2), at(6)).is_empty());
        assert!(input_sync_corridor(Loc::new(18, 12, 2), at(4)).is_empty());
    }

    #[test]
    fn exact_tree_search() {
        let mut adjacency: HashMap<String, Vec<(String, PipId)>> = HashMap::new();
        adjacency
            .entry("s".into())
            .or_default()
            .push(("a".into(), PipId(1)));
        adjacency
            .entry("s".into())
            .or_default()
            .push(("b".into(), PipId(2)));
        adjacency
            .entry("a".into())
            .or_default()
            .push(("t".into(), PipId(3)));
        adjacency
            .entry("b".into())
            .or_default()
            .push(("t".into(), PipId(4)));
        assert_eq!(
            exact_tree_route(&adjacency, "s", "t", |_| true),
            Some(vec![PipId(1), PipId(3)])
        );
        assert_eq!(
            exact_tree_route(&adjacency, "s", "t", |p| p != PipId(1)),
            Some(vec![PipId(2), PipId(4)])
        );
        assert_eq!(
            exact_tree_route(&adjacency, "s", "t", |p| p != PipId(3) && p != PipId(4)),
            None
        );
    }
}
