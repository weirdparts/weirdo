//! Slice F2: `AgrvImpl` lines 12666-14191 and 16397-16528. Entry anchors, dense
//! MCU local arcs, registered MCU inputs, MCU DOUT corridors, route-through
//! input locks.
//!
//! The negotiators below iterate `std::unordered_set<int>`/`unordered_map<int,_>`
//! and pop a `std::priority_queue` whose comparator ties; both orders steer the
//! result, so they are reproduced exactly as libc++ (the reference build's
//! standard library) produces them: [`LibcxxIntSet`] and [`LibcxxHeap`].

use super::csv::{Csv, Scan, to_int};
use super::flow::parse_wire;
use super::{Arch, McuDoutLane, mcu_dout_lane, parse_after, parse_hk};
use super::{mcu_endpoint_intent, mcu_endpoint_requirement, native_direct_d_pool_cell};
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::device::{BelId, PipId, PortType, WireId};
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

// ---- libc++ container order ----

fn libcxx_constrain_hash(h: usize, bc: usize) -> usize {
    if bc & (bc - 1) == 0 {
        h & (bc - 1)
    } else if h < bc {
        h
    } else {
        h % bc
    }
}

fn libcxx_is_hash_power2(bc: usize) -> bool {
    bc > 2 && bc & (bc - 1) == 0
}

fn libcxx_next_hash_pow2(n: usize) -> usize {
    if n < 2 {
        n
    } else {
        1usize << (usize::BITS - (n - 1).leading_zeros())
    }
}

fn libcxx_next_prime(n: usize) -> usize {
    let is_prime = |p: usize| {
        if p < 2 {
            return false;
        }
        let mut d = 2;
        while d * d <= p {
            if p.is_multiple_of(d) {
                return false;
            }
            d += 1;
        }
        true
    };
    let mut p = n;
    while !is_prime(p) {
        p += 1;
    }
    p
}

/// A `std::unordered_set<int>` reproducing libc++'s iteration order (identity
/// hash, `max_load_factor` 1): unique inserts go to the front of their bucket,
/// copy assignment re-inserts at the back of each bucket, `clear` keeps the
/// bucket count. Small sets only (membership is a linear scan).
#[derive(Clone, Debug, Default)]
pub struct LibcxxIntSet {
    bc: usize,
    order: Vec<i32>,
}

impl LibcxxIntSet {
    /// An empty set with no buckets.
    pub fn new() -> Self {
        Self::default()
    }

    fn bucket(&self, k: i32) -> usize {
        libcxx_constrain_hash(k as i64 as u64 as usize, self.bc)
    }

    /// `count(k) != 0`.
    pub fn contains(&self, k: i32) -> bool {
        self.order.contains(&k)
    }

    /// `size()`.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// `empty()`.
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Elements in libc++ iteration order.
    pub fn iter(&self) -> impl Iterator<Item = i32> + '_ {
        self.order.iter().copied()
    }

    /// `clear()`: the bucket array is kept.
    pub fn clear(&mut self) {
        self.order.clear();
    }

    /// `erase(k)`.
    pub fn remove(&mut self, k: i32) -> bool {
        match self.order.iter().position(|&x| x == k) {
            Some(i) => {
                self.order.remove(i);
                true
            }
            None => false,
        }
    }

    fn grow_for_insert(&mut self) {
        let size = self.order.len();
        if (size + 1) as f32 > self.bc as f32 || self.bc == 0 {
            let want = (2 * self.bc + usize::from(!libcxx_is_hash_power2(self.bc))).max(size + 1);
            self.rehash(want);
        }
    }

    fn rehash(&mut self, mut n: usize) {
        if n == 1 {
            n = 2;
        } else if n & (n - 1) != 0 {
            n = libcxx_next_prime(n);
        }
        if n > self.bc {
            self.do_rehash(n);
        } else if n < self.bc {
            let need = self.order.len();
            n = n.max(if libcxx_is_hash_power2(self.bc) {
                libcxx_next_hash_pow2(need)
            } else {
                libcxx_next_prime(need)
            });
            if n < self.bc {
                self.do_rehash(n);
            }
        }
    }

    /// `__do_rehash`: walk the list; a node of an already-seen bucket that is
    /// not the current run moves to the front of that bucket's run.
    fn do_rehash(&mut self, nbc: usize) {
        self.bc = nbc;
        let mut groups: Vec<(usize, Vec<i32>)> = Vec::new();
        for &k in &self.order {
            let b = libcxx_constrain_hash(k as i64 as u64 as usize, nbc);
            if groups.last().is_some_and(|g| g.0 == b) {
                groups.last_mut().unwrap().1.push(k);
            } else if let Some(g) = groups.iter_mut().find(|g| g.0 == b) {
                g.1.insert(0, k);
            } else {
                groups.push((b, vec![k]));
            }
        }
        self.order = groups.into_iter().flat_map(|g| g.1).collect();
    }

    /// `insert(k)` (unique): returns whether it was added.
    pub fn insert(&mut self, k: i32) -> bool {
        if self.contains(k) {
            return false;
        }
        self.grow_for_insert();
        let b = self.bucket(k);
        let at = self
            .order
            .iter()
            .position(|&x| self.bucket(x) == b)
            .unwrap_or(0);
        self.order.insert(at, k);
        true
    }

    fn insert_multi(&mut self, k: i32) {
        self.grow_for_insert();
        let b = self.bucket(k);
        let at = self
            .order
            .iter()
            .rposition(|&x| self.bucket(x) == b)
            .map_or(0, |i| i + 1);
        self.order.insert(at, k);
    }

    /// Copy assignment `*this = other`: this set's bucket count is kept and
    /// `other`'s elements are multi-inserted in `other`'s order.
    pub fn assign(&mut self, other: &LibcxxIntSet) {
        self.order.clear();
        for &k in &other.order {
            self.insert_multi(k);
        }
    }
}

/// A `std::priority_queue` over libc++'s `push_heap`/`pop_heap` (Floyd
/// sift-down), so entries the comparator ties pop in the same order.
/// `less(a, b)` is the C++ comparator: `a` has lower priority than `b`.
pub struct LibcxxHeap<T, F: Fn(&T, &T) -> bool> {
    v: Vec<T>,
    less: F,
}

impl<T, F: Fn(&T, &T) -> bool> LibcxxHeap<T, F> {
    /// An empty queue ordered by `less`.
    pub fn new(less: F) -> Self {
        LibcxxHeap {
            v: Vec::new(),
            less,
        }
    }

    /// `empty()`.
    pub fn is_empty(&self) -> bool {
        self.v.is_empty()
    }

    fn sift_up(&mut self, len: usize) {
        if len <= 1 {
            return;
        }
        let mut last = len - 1;
        let mut parent = (len - 2) / 2;
        if !(self.less)(&self.v[parent], &self.v[last]) {
            return;
        }
        loop {
            self.v.swap(parent, last);
            last = parent;
            if parent == 0 {
                break;
            }
            parent = (parent - 1) / 2;
            if !(self.less)(&self.v[parent], &self.v[last]) {
                break;
            }
        }
    }

    /// `push`.
    pub fn push(&mut self, x: T) {
        self.v.push(x);
        let len = self.v.len();
        self.sift_up(len);
    }

    /// `top()` then `pop()`.
    pub fn pop(&mut self) -> Option<T> {
        let len = self.v.len();
        if len > 1 {
            // Floyd: move the larger child up until the hole is a leaf.
            let mut hole = 0usize;
            let mut child = 0usize;
            loop {
                let mut child_i = 2 * child + 1;
                child = child_i;
                if child + 1 < len && (self.less)(&self.v[child_i], &self.v[child_i + 1]) {
                    child_i += 1;
                    child += 1;
                }
                self.v.swap(hole, child_i);
                hole = child_i;
                if child > (len - 2) / 2 {
                    break;
                }
            }
            let last = len - 1;
            if hole != last {
                self.v.swap(hole, last);
                self.sift_up(hole + 1);
            }
        }
        self.v.pop()
    }
}

/// `std::getline(stream, field, ',')` over one line: empty for an empty line,
/// and a trailing empty field is not produced.
fn getline_fields(line: &str) -> Vec<String> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut f: Vec<String> = line.split(',').map(str::to_string).collect();
    if line.ends_with(',') {
        f.pop();
    }
    f
}

/// `std::getline` over a whole file: lines without `\n`; the `\r` is the
/// caller's to strip. `None` when the file cannot be opened.
fn getline_lines(path: &str) -> Option<Vec<String>> {
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    Some(text.split_terminator('\n').map(str::to_string).collect())
}

/// `sscanf(tile, "X%dY%d", &x, &y)`: assigns what matched, returns the count.
fn scan_xy(tile: &str, x: &mut i32, y: &mut i32) -> i32 {
    let mut s = Scan::new(tile);
    if s.lit("X").is_none() {
        return 0;
    }
    let Some(vx) = s.int() else { return 0 };
    *x = vx;
    if s.lit("Y").is_none() {
        return 1;
    }
    let Some(vy) = s.int() else { return 1 };
    *y = vy;
    2
}

fn all_bels(ctx: &Ctx) -> impl Iterator<Item = BelId> + use<> {
    (0..ctx.dev.bels.len() as u32).map(BelId)
}

/// `entry_reach`: the full downhill cone of an entry wire, memoised.
fn entry_reach<'a>(
    ctx: &Ctx,
    cache: &'a mut HashMap<i32, HashSet<i32>>,
    source: WireId,
) -> &'a HashSet<i32> {
    cache.entry(source.0 as i32).or_insert_with(|| {
        let mut seen: HashSet<i32> = HashSet::from([source.0 as i32]);
        let mut q = vec![source];
        let mut h = 0;
        while h < q.len() {
            for &pip in ctx.dev.pips_downhill(q[h]) {
                let dst = ctx.dev.pip(pip).dst;
                if seen.insert(dst.0 as i32) {
                    q.push(dst);
                }
            }
            h += 1;
        }
        seen
    })
}

/// Size of the uphill cone of `target` (`pool`/`unordered_set` size).
fn uphill_cone_size(ctx: &Ctx, target: WireId) -> i32 {
    let mut uphill: HashSet<WireId> = HashSet::from([target]);
    let mut q = vec![target];
    let mut head = 0;
    while head < q.len() {
        for &pip in ctx.dev.pips_uphill(q[head]) {
            let src = ctx.dev.pip(pip).src;
            if uphill.insert(src) {
                q.push(src);
            }
        }
        head += 1;
    }
    uphill.len() as i32
}

// ---- pack_entry_anchor ----

struct Entry {
    cell: CellIdx,
    pins: Vec<(WireId, Id)>,
    roots: Vec<String>,
    candidates: Vec<BelId>,
    forced_bel: String,
    preferred_row: i32,
}

#[derive(Clone)]
struct ConsumerRule {
    token: String,
    bel: String,
    evidence: String,
    pin: i32,
}

/// The simultaneous wire-claimed corridor trial of `pack_entry_anchor`.
struct EntryTrial {
    earcs: Vec<(usize, usize)>,
    assigned: Vec<i32>,
    taken_bels: HashSet<u32>,
    claim: HashMap<i32, usize>,
    claimed: Vec<Vec<i32>>,
    claimed_pips: Vec<Vec<PipId>>,
    efails: Vec<i32>,
    pend: VecDeque<usize>,
    reanchors: i32,
    hist: HashMap<i32, i32>,
    contested: Vec<i32>,
}

impl EntryTrial {
    fn pick_next(&self, arch: &Arch, entries: &[Entry], ei: usize, after: i32) -> i32 {
        for ci in (after + 1)..entries[ei].candidates.len() as i32 {
            let b = entries[ei].candidates[ci as usize];
            if arch.check_bel_avail(b) && !self.taken_bels.contains(&b.0) {
                return ci;
            }
        }
        -1
    }

    fn root_of(&self, entries: &[Entry], k: usize) -> WireId {
        let (e, p) = self.earcs[k];
        entries[e].pins[p].0
    }

    #[allow(clippy::too_many_arguments)]
    fn earc_bfs(
        &mut self,
        ctx: &Ctx,
        entries: &[Entry],
        ai: usize,
        permissive: bool,
        path: &mut Vec<i32>,
        route: &mut Vec<PipId>,
        blockers: &mut LibcxxIntSet,
    ) -> bool {
        path.clear();
        route.clear();
        blockers.clear();
        self.contested.clear();
        let (ei, pi) = self.earcs[ai];
        let e = &entries[ei];
        let source = e.pins[pi].0;
        let bel = e.candidates[self.assigned[ei] as usize];
        let target = ctx.dev.bel_pin_wire(bel, e.pins[pi].1);
        if source.is_none() || target.is_none() {
            return false;
        }
        let mut pq = LibcxxHeap::new(|a: &(i32, WireId), b: &(i32, WireId)| a.0 > b.0);
        let mut previous: HashMap<i32, PipId> = HashMap::new();
        let mut dist: HashMap<i32, i32> = HashMap::new();
        pq.push((0, source));
        dist.insert(source.0 as i32, 0);
        previous.insert(source.0 as i32, PipId::NONE);
        while let Some((cost, w)) = pq.pop() {
            if w == target {
                break;
            }
            if dist.get(&(w.0 as i32)).is_some_and(|&d| cost > d) {
                continue;
            }
            for &pip in ctx.dev.pips_downhill(w) {
                let dst = ctx.dev.pip(pip).dst;
                if ctx.bound_wire_net(dst).is_some() {
                    continue;
                }
                let di = dst.0 as i32;
                if let Some(&cl) = self.claim.get(&di)
                    && self.root_of(entries, cl) != source
                    && !permissive
                {
                    continue;
                }
                let c = cost + 1 + self.hist.get(&di).copied().unwrap_or(0);
                if dist.get(&di).is_none_or(|&d| c < d) {
                    dist.insert(di, c);
                    previous.insert(di, pip);
                    pq.push((c, dst));
                }
            }
        }
        if !previous.contains_key(&(target.0 as i32)) {
            return false;
        }
        let mut cursor = target;
        while cursor != source {
            let ci = cursor.0 as i32;
            let pip = previous[&ci];
            path.push(ci);
            route.push(pip);
            if let Some(&cl) = self.claim.get(&ci)
                && self.root_of(entries, cl) != source
            {
                blockers.insert(cl as i32);
                self.contested.push(ci);
            }
            cursor = ctx.dev.pip(pip).src;
        }
        route.reverse();
        true
    }

    fn move_entry(&mut self, arch: &Arch, entries: &[Entry], mi: usize) -> bool {
        let nx = if self.reanchors > 0 {
            self.pick_next(arch, entries, mi, self.assigned[mi])
        } else {
            -1
        };
        if nx < 0 {
            return false;
        }
        self.reanchors -= 1;
        self.taken_bels
            .remove(&entries[mi].candidates[self.assigned[mi] as usize].0);
        self.assigned[mi] = nx;
        self.taken_bels
            .insert(entries[mi].candidates[nx as usize].0);
        for k in 0..self.earcs.len() {
            if self.earcs[k].0 != mi {
                continue;
            }
            for w in std::mem::take(&mut self.claimed[k]) {
                self.claim.remove(&w);
            }
            self.claimed_pips[k].clear();
            self.efails[k] = (self.efails[k] - 4).max(0);
            self.pend.push_back(k);
        }
        true
    }
}

// ---- lock_mcu_dout_corridors ----

struct CorridorItem {
    label: String,
    net: NetIdx,
    source: WireId,
    target: WireId,
    reach: i32,
}

impl Arch {
    /// `pack_entry_anchor` (line 12666): anchor every unplaced consumer of a
    /// direct MCU_DIN input before condplace, on a slice carrying every
    /// hard-input pin, with a simultaneous wire-claimed corridor trial whose
    /// paths are then reserved.
    pub fn pack_entry_anchor(&mut self) -> Result<()> {
        if self.ctx.env.is_set("AGRV2K_NO_ENTRY_ANCHOR") {
            return Ok(()); // crash/behaviour bisection switch
        }
        let mut reach_cache: HashMap<i32, HashSet<i32>> = HashMap::new();
        let mut entries: Vec<Entry> = Vec::new();
        {
            let ctx = &self.ctx;
            for ci in ctx.cell_list() {
                let c = ctx.cell(ci);
                if c.ty != ids::GENERIC_SLICE || c.bel.is_some() || c.cluster.is_some() {
                    continue;
                }
                if native_direct_d_pool_cell(ctx, Some(ci)) {
                    continue; // HeAP chooses the pool site; router2 negotiates the ingress
                }
                let typed_endpoint = mcu_endpoint_requirement(ctx, Some(ci));
                if typed_endpoint.malformed() {
                    bail!(
                        "agrv2k: entry anchor rejects malformed typed MCU endpoint on '{}': {}",
                        ctx.cell_name(ci),
                        typed_endpoint.error
                    );
                }
                if typed_endpoint.active {
                    continue; // native placer owns this exact one-lane consumer
                }
                // Exit drivers are anchored by pack_exit_anchor.
                let mut drives_exit = false;
                for (_, port) in c.ports.iter() {
                    let (PortType::Out, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    for (_, user) in ctx.net(net).users.iter() {
                        let ut = ctx.cell(user.cell).ty;
                        if ut == ids::MCU_DOUT
                            || ut == ids::MCU_AHB_HREADYOUT
                            || ut == ids::MCU_AHB_HRESP
                        {
                            drives_exit = true;
                            break;
                        }
                    }
                    if drives_exit {
                        break;
                    }
                }
                if drives_exit {
                    continue;
                }
                let mut pins: Vec<(WireId, Id)> = Vec::new();
                let mut roots: Vec<String> = Vec::new();
                let mut placed_sources = true;
                for (&pname, port) in c.ports.iter() {
                    let (PortType::In, Some(net)) = (port.dir, port.net) else {
                        continue;
                    };
                    let Some(drv) = ctx.net(net).driver else {
                        continue;
                    };
                    if ctx.cell(drv.cell).ty != ids::MCU_DIN {
                        continue;
                    }
                    let din = ctx.cell(drv.cell);
                    if din.bel.is_none() {
                        placed_sources = false;
                        break;
                    }
                    pins.push((ctx.bel_pin_wire_checked(din.bel, drv.port)?, pname));
                    roots.push(format!("{}:{}", ctx.s(din.name), ctx.s(pname)));
                }
                if pins.is_empty() || !placed_sources {
                    continue;
                }
                let requested_bel = c
                    .attrs
                    .get(&ids::BEL)
                    .map(|p| p.as_string().to_string())
                    .unwrap_or_default();
                entries.push(Entry {
                    cell: ci,
                    pins,
                    roots,
                    candidates: Vec::new(),
                    forced_bel: requested_bel,
                    preferred_row: 9,
                });
            }
        }
        // Exact silicon-qualified hard-input consumer footprints.
        let mut consumer_rules: Vec<ConsumerRule> = Vec::new();
        {
            let p = self.path("mcu_logic_consumer_footprints.csv");
            if std::fs::File::open(&p).is_ok() {
                let mut rules = Csv::open(&p)?;
                rules.next()?; // header
                while rules.next()? {
                    consumer_rules.push(ConsumerRule {
                        token: rules.at(0).to_string(),
                        bel: rules.at(1).to_string(),
                        evidence: rules.at(3).to_string(),
                        pin: to_int(rules.at(2), -1),
                    });
                }
            }
        }
        // Pass 1: the (at most one) matching rule of every eligible single-pin
        // entry, without mutating anything yet.
        let mut matches: Vec<(usize, ConsumerRule)> = Vec::new();
        for (ei, e) in entries.iter().enumerate() {
            if e.pins.len() != 1 {
                continue;
            }
            let entry_net = self.ctx.get_port(e.cell, e.pins[0].1);
            let entry_users = entry_net.map_or(0, |n| self.ctx.net(n).users.len());
            if entry_net.is_none() || entry_users != 1 {
                continue; // fanout needs one separately qualified identity-buffer footprint
            }
            for rule in &consumer_rules {
                if !e.roots[0].contains(&rule.token) {
                    continue;
                }
                if rule.pin < 0 || rule.pin >= 4 {
                    bail!(
                        "agrv2k: invalid qualified MCU consumer pin {} for '{}'",
                        rule.pin,
                        rule.token
                    );
                }
                matches.push((ei, rule.clone()));
                break;
            }
        }
        // Pass 2: a physical (bel, pin) site claimed by two distinct tokens is
        // a contradiction between two captures; drop both preferences.
        // (`std::unordered_map<std::string, _>` iteration: libc++ hashes the
        // key with CityHash; sites are visited here in first-claim order.)
        let strict_collisions = self.ctx.env.is_set("AGRV2K_STRICT_FOOTPRINT_COLLISIONS");
        let mut site_order: Vec<String> = Vec::new();
        let mut site_matches: HashMap<String, Vec<usize>> = HashMap::new();
        for (mi, (_, rule)) in matches.iter().enumerate() {
            let key = format!("{}#{}", rule.bel, rule.pin);
            if !site_matches.contains_key(&key) {
                site_order.push(key.clone());
            }
            site_matches.entry(key).or_default().push(mi);
        }
        let mut dropped: HashSet<usize> = HashSet::new();
        for key in &site_order {
            let idxs = &site_matches[key];
            let mut distinct: Vec<usize> = Vec::new();
            for &idx in idxs {
                if !distinct
                    .iter()
                    .any(|&d| matches[d].1.token == matches[idx].1.token)
                {
                    distinct.push(idx);
                }
            }
            if distinct.len() < 2 {
                continue; // same site, same signal (or only one claimant)
            }
            let mut listing = String::new();
            for &d in &distinct {
                if !listing.is_empty() {
                    listing += " and ";
                }
                listing += &format!("'{}' ({})", matches[d].1.token, matches[d].1.evidence);
            }
            let site_bel = &matches[idxs[0]].1.bel;
            let site_pin = matches[idxs[0]].1.pin;
            if strict_collisions {
                bail!(
                    "agrv2k: mcu_logic_consumer_footprints.csv claims ({}, pin {}) twice: {} -- AGRV2K_STRICT_FOOTPRINT_COLLISIONS is set, refusing to guess",
                    site_bel,
                    site_pin,
                    listing
                );
            }
            self.ctx.log.warning(format!(
                "agrv2k: mcu_logic_consumer_footprints.csv claims ({}, pin {}) twice: {} -- two silicon captures contradict each other at this exact site, so neither is trustworthy; DROPPING BOTH preferences and falling back to the general reach-based candidate search for these signals",
                site_bel, site_pin, listing
            ));
            for &idx in idxs {
                dropped.insert(idx);
            }
        }
        // Pass 3: apply the surviving matches.
        for (mi, (entry_idx, rule)) in matches.iter().enumerate() {
            if dropped.contains(&mi) {
                continue;
            }
            let e = &mut entries[*entry_idx];
            let old_port = e.pins[0].1;
            let new_port = [ids::I0, ids::I1, ids::I2, ids::I3][rule.pin as usize];
            if old_port != new_port {
                let ctx = &mut self.ctx;
                let old_name = ctx.s(old_port).as_bytes();
                let old_pin = if old_name.len() == 4
                    && old_name[0] == b'I'
                    && old_name[1] == b'['
                    && old_name[3] == b']'
                {
                    old_name[2] as i32 - b'0' as i32
                } else {
                    -1
                };
                let init = ctx.cell(e.cell).params.get(&ids::INIT).cloned();
                let Some(init) = init.filter(|_| (0..4).contains(&old_pin)) else {
                    bail!(
                        "agrv2k: cannot permute qualified MCU consumer '{}'.{}",
                        ctx.cell_name(e.cell),
                        ctx.s(old_port)
                    );
                };
                let old_net = ctx.get_port(e.cell, old_port);
                let new_net = ctx.get_port(e.cell, new_port);
                let old_init = init.as_int64() as u64;
                let mut new_init: u64 = 0;
                for index in 0..16 {
                    let mut old_index = index;
                    let abit = (index >> old_pin) & 1;
                    let bbit = (index >> rule.pin) & 1;
                    if abit != bbit {
                        old_index ^= (1 << old_pin) | (1 << rule.pin);
                    }
                    if (old_init >> old_index) & 1 != 0 {
                        new_init |= 1u64 << index;
                    }
                }
                ctx.disconnect_port(e.cell, old_port);
                ctx.disconnect_port(e.cell, new_port);
                if let Some(n) = new_net {
                    ctx.connect_port(e.cell, old_port, n);
                }
                if let Some(n) = old_net {
                    ctx.connect_port(e.cell, new_port, n);
                }
                ctx.cell_mut(e.cell)
                    .params
                    .insert(ids::INIT, Property::int(new_init as i64, 16));
                e.pins[0].1 = new_port;
                ctx.log.info(format!(
                    "agrv2k: qualified MCU consumer permuted '{}'.{} -> {}",
                    ctx.cell_name(e.cell),
                    ctx.s(old_port),
                    ctx.s(new_port)
                ));
            }
            if !e.forced_bel.is_empty() && e.forced_bel != rule.bel {
                bail!(
                    "agrv2k: explicit BEL '{}' conflicts with MCU consumer footprint '{}'",
                    e.forced_bel,
                    rule.bel
                );
            }
            e.forced_bel = rule.bel.clone();
        }
        // Validate the wide-MCU atlas source pools and record each entry's row.
        let mut hwdata_roots: BTreeMap<i32, HashSet<i32>> = BTreeMap::new();
        let mut address_control_roots: BTreeMap<i32, HashSet<i32>> = BTreeMap::new();
        for e in entries.iter_mut() {
            let ctx = &self.ctx;
            let (mut row_sum, mut row_count) = (0, 0);
            for pi in 0..e.pins.len() {
                let (mut x, mut y) = (-1, -1);
                let wname = ctx.wire_name(e.pins[pi].0);
                let Some((tile, res, idx)) = parse_wire(wname) else {
                    continue;
                };
                if scan_xy(tile, &mut x, &mut y) != 2 {
                    continue;
                }
                row_sum += y;
                row_count += 1;
                if e.roots[pi].contains("hwdata") {
                    if x != 13 || (y != 9 && y != 10) {
                        bail!(
                            "agrv2k: HWDATA entry root '{}' is outside the atlas source pools",
                            wname
                        );
                    }
                    hwdata_roots
                        .entry(y)
                        .or_default()
                        .insert(e.pins[pi].0.0 as i32);
                }
                let root_name = &e.roots[pi];
                let habit = parse_after(root_name, "haddr");
                let (mut expected_row, mut expected_buf) = (-1, -1);
                if (0..=9).contains(&habit) {
                    expected_row = 12;
                    expected_buf = habit + 10;
                } else if (10..=29).contains(&habit) {
                    expected_row = 11;
                    expected_buf = habit - 10;
                } else if (30..=31).contains(&habit) {
                    expected_row = 10;
                    expected_buf = habit - 30;
                } else if root_name.contains("hready") && !root_name.contains("hreadyout") {
                    expected_row = 12;
                    expected_buf = 0;
                } else {
                    let mut control_bit = parse_after(root_name, "htrans");
                    if (0..=1).contains(&control_bit) {
                        expected_row = 12;
                        expected_buf = control_bit + 1;
                    } else {
                        control_bit = parse_after(root_name, "hsize");
                        if (0..=2).contains(&control_bit) {
                            expected_row = 12;
                            expected_buf = control_bit + 3;
                        } else {
                            control_bit = parse_after(root_name, "hburst");
                            if (0..=2).contains(&control_bit) {
                                expected_row = 12;
                                expected_buf = control_bit + 6;
                            } else if root_name.contains("hwrite") {
                                expected_row = 12;
                                expected_buf = 9;
                            }
                        }
                    }
                }
                if expected_row >= 0 {
                    if x != 13 || y != expected_row || res != "BufMUX" || idx != expected_buf {
                        bail!(
                            "agrv2k: address/control entry root '{}' violates its fixed X13Y{}_BufMUX{:02} assignment",
                            wname,
                            expected_row,
                            expected_buf
                        );
                    }
                    address_control_roots
                        .entry(y)
                        .or_default()
                        .insert(e.pins[pi].0.0 as i32);
                }
            }
            if row_count != 0 {
                e.preferred_row = (row_sum + row_count / 2) / row_count;
            }
        }
        // `map[k]` inserts `k`, so the summaries below always print.
        let h10 = hwdata_roots.entry(10).or_default().len();
        if h10 > 18 || hwdata_roots.entry(9).or_default().len() > 14 {
            bail!(
                "agrv2k: wide MCU source allocation exceeds atlas capacity (X13Y10 {}/18, X13Y9 {}/14)",
                h10,
                hwdata_roots.entry(9).or_default().len()
            );
        }
        if !hwdata_roots.is_empty() {
            self.ctx.log.info(format!(
                "agrv2k: allocated HWDATA sources before consumers (X13Y10 {}/18, X13Y9 {}/14)",
                hwdata_roots.entry(10).or_default().len(),
                hwdata_roots.entry(9).or_default().len()
            ));
        }
        let a12 = address_control_roots.entry(12).or_default().len();
        let over = a12 > 20 || address_control_roots.entry(11).or_default().len() > 20 || {
            address_control_roots.entry(10).or_default().len() > 2
        };
        let (a11, a10) = (
            address_control_roots.entry(11).or_default().len(),
            address_control_roots.entry(10).or_default().len(),
        );
        if over {
            bail!(
                "agrv2k: fixed address/control root allocation exceeds atlas capacity (X13Y12 {}/20, X13Y11 {}/20, X13Y10 {}/2)",
                a12,
                a11,
                a10
            );
        }
        if !address_control_roots.is_empty() {
            self.ctx.log.info(format!(
                "agrv2k: allocated each fixed address/control root before consumers (X13Y12 {}/20, X13Y11 {}/20, X13Y10 {}/2)",
                a12, a11, a10
            ));
        }

        for e in entries.iter_mut() {
            let ctx = &self.ctx;
            // forced_bel is a SOFT preference, folded into the front below.
            for b in all_bels(ctx) {
                if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !self.check_bel_avail(b) {
                    continue;
                }
                let mut ok = true;
                for pin in &e.pins {
                    let pw = ctx.bel_pin_wire_checked(b, pin.1)?;
                    if pw.is_none()
                        || !entry_reach(ctx, &mut reach_cache, pin.0).contains(&(pw.0 as i32))
                    {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    e.candidates.push(b);
                }
            }
            if e.candidates.is_empty() {
                let mut what = String::new();
                for r in &e.roots {
                    if !what.is_empty() {
                        what += ", ";
                    }
                    what += r;
                }
                for b in all_bels(ctx) {
                    if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || self.check_bel_avail(b) {
                        continue;
                    }
                    let mut reachable = true;
                    for pin in &e.pins {
                        let pw = ctx.bel_pin_wire_checked(b, pin.1)?;
                        if pw.is_none()
                            || !entry_reach(ctx, &mut reach_cache, pin.0).contains(&(pw.0 as i32))
                        {
                            reachable = false;
                            break;
                        }
                    }
                    if reachable {
                        let occupant = ctx.bound_bel_cell(b);
                        ctx.log.info(format!(
                            "agrv2k:   reachable entry BEL {} is occupied by '{}'",
                            ctx.bel_name(b),
                            occupant.map_or("?", |o| ctx.cell_name(o))
                        ));
                    }
                }
                for pin in &e.pins {
                    let n = entry_reach(ctx, &mut reach_cache, pin.0).len();
                    ctx.log.info(format!(
                        "agrv2k:   entry cone from wire {}: {} wires",
                        ctx.wire_name(pin.0),
                        n
                    ));
                }
                bail!(
                    "agrv2k: no strict-graph slice carries all {} MCU input pin(s) of '{}' ({})",
                    e.pins.len(),
                    ctx.cell_name(e.cell),
                    what
                );
            }
            // Nearest-first.
            let (mut rx, mut ry) = (13, 9);
            if let Some((rt, _, _)) = parse_wire(ctx.wire_name(e.pins[0].0)) {
                scan_xy(rt, &mut rx, &mut ry);
            }
            let preferred_row = e.preferred_row;
            e.candidates.sort_by_key(|&b| {
                let l = ctx.bel_location(b);
                (
                    (l.y - preferred_row).abs(),
                    (l.x - rx).abs() + (l.y - ry).abs(),
                    l.x,
                    l.y,
                    l.z,
                )
            });
            // Soft preference: the qualified forced BEL goes first.
            if !e.forced_bel.is_empty()
                && let Some(it) = e
                    .candidates
                    .iter()
                    .position(|&b| ctx.bel_name(b) == e.forced_bel)
            {
                let preferred = e.candidates.remove(it);
                e.candidates.insert(0, preferred);
            }
        }
        // Tightest pools first; a forced BEL sorts as a pool of one.
        entries.sort_by_key(|e| {
            if e.forced_bel.is_empty() {
                e.candidates.len()
            } else {
                1
            }
        });

        // Simultaneous wire-claimed corridor trial; nothing binds until it routes.
        let mut trial = EntryTrial {
            earcs: Vec::new(),
            assigned: vec![-1; entries.len()],
            taken_bels: HashSet::new(),
            claim: HashMap::new(),
            claimed: Vec::new(),
            claimed_pips: Vec::new(),
            efails: Vec::new(),
            pend: VecDeque::new(),
            reanchors: 256,
            hist: HashMap::new(),
            contested: Vec::new(),
        };
        for ei in 0..entries.len() {
            trial.assigned[ei] = trial.pick_next(self, &entries, ei, -1);
            if trial.assigned[ei] < 0 {
                bail!(
                    "agrv2k: MCU input consumer '{}' lost every candidate slice to earlier anchors",
                    self.ctx.cell_name(entries[ei].cell)
                );
            }
            trial
                .taken_bels
                .insert(entries[ei].candidates[trial.assigned[ei] as usize].0);
        }
        for (ei, e) in entries.iter().enumerate() {
            for pi in 0..e.pins.len() {
                trial.earcs.push((ei, pi));
            }
        }
        let n_earcs = trial.earcs.len();
        trial.claimed = vec![Vec::new(); n_earcs];
        trial.claimed_pips = vec![Vec::new(); n_earcs];
        trial.efails = vec![0; n_earcs];
        trial.pend = (0..n_earcs).collect();
        let mut ebudget = 4000;
        while let Some(ai) = trial.pend.pop_front() {
            let ctx = &self.ctx;
            let mut path: Vec<i32> = Vec::new();
            let mut route: Vec<PipId> = Vec::new();
            let mut blockers = LibcxxIntSet::new();
            if trial.earc_bfs(
                ctx,
                &entries,
                ai,
                false,
                &mut path,
                &mut route,
                &mut blockers,
            ) {
                for &w in &path {
                    trial.claim.insert(w, ai);
                }
                trial.claimed[ai] = path;
                trial.claimed_pips[ai] = route;
                continue;
            }
            let permissive_ok = trial.earc_bfs(
                ctx,
                &entries,
                ai,
                true,
                &mut path,
                &mut route,
                &mut blockers,
            );
            if !permissive_ok || blockers.is_empty() {
                bail!(
                    "agrv2k: no entry-anchor route at all for MCU input consumer '{}' (permissive={} blockers={})",
                    ctx.cell_name(entries[trial.earcs[ai].0].cell),
                    i32::from(permissive_ok),
                    blockers.len()
                );
            }
            trial.efails[ai] += 1;
            // Negotiate long before moving.
            if trial.efails[ai] >= 10 {
                let ei = trial.earcs[ai].0;
                if trial.move_entry(self, &entries, ei) {
                    continue;
                }
                let mut moved_blocker = false;
                for bi in blockers.iter().collect::<Vec<_>>() {
                    if trial.move_entry(self, &entries, trial.earcs[bi as usize].0) {
                        moved_blocker = true;
                        break;
                    }
                }
                if moved_blocker {
                    trial.efails[ai] = (trial.efails[ai] - 4).max(0);
                    trial.pend.push_front(ai);
                    continue;
                }
                if trial.efails[ai] >= 60 {
                    ctx.log.info(format!(
                        "agrv2k: STUCK detail: reanchors_left={} ebudget={} assigned={}/{} root={}",
                        trial.reanchors,
                        ebudget,
                        trial.assigned[ei],
                        entries[ei].candidates.len(),
                        ctx.wire_name(entries[ei].pins[trial.earcs[ai].1].0)
                    ));
                    for &w in &trial.contested {
                        let owner = trial.claim.get(&w).copied();
                        let (oname, oroot) = match owner {
                            None => ("?", "?"),
                            Some(o) => {
                                let (oe, op) = trial.earcs[o];
                                (
                                    ctx.cell_name(entries[oe].cell),
                                    ctx.wire_name(entries[oe].pins[op].0),
                                )
                            }
                        };
                        ctx.log.info(format!(
                            "agrv2k: STUCK contested wire idx {} owner-entry '{}' root {}",
                            w, oname, oroot
                        ));
                    }
                    bail!(
                        "agrv2k: entry-anchor negotiation stuck at MCU input consumer '{}' (no remaining candidates on any side, fails={})",
                        ctx.cell_name(entries[ei].cell),
                        trial.efails[ai]
                    );
                }
            }
            ebudget -= blockers.len() as i32;
            if ebudget < 0 {
                bail!(
                    "agrv2k: entry-anchor trial exceeded its rip-up budget at '{}'",
                    ctx.cell_name(entries[trial.earcs[ai].0].cell)
                );
            }
            for &w in &trial.contested {
                *trial.hist.entry(w).or_insert(0) += 4; // steer both parties away
            }
            for bi in blockers.iter() {
                let bi = bi as usize;
                for w in std::mem::take(&mut trial.claimed[bi]) {
                    trial.claim.remove(&w);
                }
                trial.claimed_pips[bi].clear();
                trial.pend.push_back(bi);
            }
            trial.pend.push_front(ai);
        }
        let mut bound = 0;
        for ei in 0..entries.len() {
            let b = entries[ei].candidates[trial.assigned[ei] as usize];
            let cell = entries[ei].cell;
            // An established binding to the very same qualified BEL is idempotent.
            let cur = self.ctx.cell(cell).bel;
            if cur.is_none() {
                self.bind_bel(b, cell, Strength::Locked);
                bound += 1;
            } else if cur != b {
                bail!(
                    "agrv2k: MCU input consumer '{}' was bound to a BEL other than its corridor-trialed assignment",
                    self.ctx.cell_name(cell)
                );
            }
            if let Some(requested) = self.ctx.cell(cell).attrs.get(&ids::BEL) {
                if requested.as_string() != self.ctx.bel_name(b) {
                    bail!(
                        "agrv2k: MCU input consumer '{}' explicit BEL disagrees with its corridor-trialed assignment",
                        self.ctx.cell_name(cell)
                    );
                }
                self.ctx.cell_mut(cell).attrs.remove(&ids::BEL);
            }
            let row = entries[ei].preferred_row;
            let attrs = &mut self.ctx.cell_mut(cell).attrs;
            attrs.insert(ids::AGRV2K_MCU_PINPACKED, Property::from(1));
            attrs.insert(ids::AGRV2K_MCU_ENTRY_ROW, Property::from(i64::from(row)));
        }
        // Reserve the trial's paths now; shared prefixes of one net bind once.
        let mut locked = 0;
        for ai in 0..trial.earcs.len() {
            let (ei, pi) = trial.earcs[ai];
            let e = &entries[ei];
            let Some(net) = self.ctx.get_port(e.cell, e.pins[pi].1) else {
                bail!(
                    "agrv2k: allocated MCU entry pin on '{}' lost its net",
                    self.ctx.cell_name(e.cell)
                );
            };
            let source = e.pins[pi].0;
            match self.ctx.bound_wire_net(source) {
                None => self.bind_wire(source, net, Strength::Locked)?,
                Some(owner) if owner != net => bail!(
                    "agrv2k: allocated MCU entry source for '{}' is already owned by '{}'",
                    self.ctx.cell_name(e.cell),
                    self.ctx.net_name(owner)
                ),
                Some(_) => {}
            }
            for &pip in &trial.claimed_pips[ai] {
                let dst = self.ctx.dev.pip(pip).dst;
                let owner = self.ctx.bound_wire_net(dst);
                if owner == Some(net) {
                    continue;
                }
                if owner.is_some() || !self.check_pip_avail_for_net(pip, Some(net)) {
                    bail!(
                        "agrv2k: allocated MCU entry route for '{}' changed before reservation",
                        self.ctx.cell_name(e.cell)
                    );
                }
                self.bind_pip(pip, net, Strength::Locked)?;
                locked += 1;
            }
        }
        if bound != 0 {
            self.ctx.log.info(format!(
                "agrv2k: entry-anchored {} MCU input consumer(s) and reserved {} pip(s) from the corridor-trialed assignment",
                bound, locked
            ));
        }
        Ok(())
    }

    /// `lock_dense_mcu_local_arcs` (line 13387): reserve dense same-tile arcs
    /// after the MCU entry/exit negotiators, least flexible first.
    pub fn lock_dense_mcu_local_arcs(&mut self) -> Result<()> {
        let active = self.ctx.cells.values().any(|&c| {
            self.ctx
                .cell(c)
                .attrs
                .contains_key(&ids::AGRV2K_DENSE_MCU_ODD_OK)
        });
        if !active {
            return Ok(());
        }
        struct Arc {
            net: NetIdx,
            user: CellIdx,
            port: Id,
            tile: i32,
            flex: i32,
        }
        let mut arcs: Vec<Arc> = Vec::new();
        {
            let ctx = &self.ctx;
            for net in ctx.net_list() {
                let Some(drv) = ctx.net(net).driver else {
                    continue;
                };
                let driver = ctx.cell(drv.cell);
                if driver.ty != ids::GENERIC_SLICE || driver.bel.is_none() {
                    continue;
                }
                let dl = ctx.bel_location(driver.bel);
                let tile = super::tkey(dl.x, dl.y);
                for (_, user) in ctx.net(net).users.iter() {
                    let uc = ctx.cell(user.cell);
                    if uc.ty != ids::GENERIC_SLICE || uc.bel.is_none() {
                        continue;
                    }
                    let ul = ctx.bel_location(uc.bel);
                    if super::tkey(ul.x, ul.y) != tile {
                        continue;
                    }
                    let target = ctx.bel_pin_wire_checked(uc.bel, user.port)?;
                    let mut uphill: HashSet<i32> = HashSet::from([target.0 as i32]);
                    let mut q = vec![target];
                    let mut head = 0;
                    while head < q.len() {
                        for &pip in ctx.dev.pips_uphill(q[head]) {
                            let pl = ctx.pip_location(pip);
                            if super::tkey(pl.x, pl.y) != tile {
                                continue;
                            }
                            let src = ctx.dev.pip(pip).src;
                            if uphill.insert(src.0 as i32) {
                                q.push(src);
                            }
                        }
                        head += 1;
                    }
                    arcs.push(Arc {
                        net,
                        user: user.cell,
                        port: user.port,
                        tile,
                        flex: uphill.len() as i32,
                    });
                }
            }
            arcs.sort_by(|a, b| {
                a.flex.cmp(&b.flex).then_with(|| {
                    let (an, bn) = (ctx.net(a.net).name, ctx.net(b.net).name);
                    if an != bn {
                        ctx.s(an).cmp(ctx.s(bn))
                    } else {
                        ctx.cell_name(a.user).cmp(ctx.cell_name(b.user))
                    }
                })
            });
        }
        let (mut locked_arcs, mut locked_pips, mut deferred_arcs) = (0, 0, 0);
        for arc in &arcs {
            let drv = self.ctx.net(arc.net).driver.expect("driven");
            let source = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(drv.cell).bel, drv.port)?;
            let target = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(arc.user).bel, arc.port)?;
            let source_owner = self.ctx.bound_wire_net(source);
            if source_owner.is_some_and(|o| o != arc.net) {
                deferred_arcs += 1;
                continue;
            }
            if self.ctx.bound_wire_net(target) == Some(arc.net) {
                locked_arcs += 1;
                continue;
            }
            let mut q = vec![source];
            let mut previous: HashMap<i32, PipId> = HashMap::new();
            previous.insert(source.0 as i32, PipId::NONE);
            let mut head = 0;
            while head < q.len() && !previous.contains_key(&(target.0 as i32)) {
                for &pip in self.ctx.dev.pips_downhill(q[head]) {
                    let pl = self.ctx.pip_location(pip);
                    if super::tkey(pl.x, pl.y) != arc.tile
                        || !self.check_pip_avail_for_net(pip, Some(arc.net))
                    {
                        continue;
                    }
                    let dst = self.ctx.dev.pip(pip).dst;
                    if self.ctx.bound_wire_net(dst).is_some_and(|o| o != arc.net) {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(v) =
                        previous.entry(dst.0 as i32)
                    {
                        v.insert(pip);
                        q.push(dst);
                    }
                }
                head += 1;
            }
            if !previous.contains_key(&(target.0 as i32)) {
                deferred_arcs += 1;
                continue;
            }
            let mut route: Vec<PipId> = Vec::new();
            let mut cursor = target;
            while cursor != source {
                let pip = previous[&(cursor.0 as i32)];
                route.push(pip);
                cursor = self.ctx.dev.pip(pip).src;
            }
            route.reverse();
            if source_owner.is_none() {
                self.bind_wire(source, arc.net, Strength::Locked)?;
            }
            for pip in route {
                let dst = self.ctx.dev.pip(pip).dst;
                if self.ctx.bound_wire_net(dst) == Some(arc.net) {
                    continue;
                }
                self.bind_pip(pip, arc.net, Strength::Locked)?;
                locked_pips += 1;
            }
            locked_arcs += 1;
        }
        self.ctx.log.info(format!(
            "agrv2k: post-corridor pre-routed {} dense same-tile arc(s) over {} strict pip(s); {} deferred to router2",
            locked_arcs, locked_pips, deferred_arcs
        ));
        Ok(())
    }

    /// The MCU_DIN cell driving an input port, if placed (`hard_source_of`).
    fn hard_source_of(&self, dir: PortType, net: Option<NetIdx>) -> Option<PortRef> {
        let net = net?;
        if dir != PortType::In {
            return None;
        }
        let drv = self.ctx.net(net).driver?;
        let din = self.ctx.cell(drv.cell);
        if din.ty != ids::MCU_DIN || din.bel.is_none() {
            return None;
        }
        Some(drv)
    }

    /// Whether every hard-input pin of `user` placed at `bel` lies in its
    /// entry's downhill cone.
    fn hard_inputs_reach(
        &self,
        cache: &mut HashMap<i32, HashSet<i32>>,
        user: CellIdx,
        bel: BelId,
    ) -> Result<bool> {
        let ctx = &self.ctx;
        for (&pname, port) in ctx.cell(user).ports.iter() {
            let Some(drv) = self.hard_source_of(port.dir, port.net) else {
                continue;
            };
            let ew = ctx.bel_pin_wire_checked(ctx.cell(drv.cell).bel, drv.port)?;
            let pw = ctx.bel_pin_wire_checked(bel, pname)?;
            if ew.is_none() || pw.is_none() || !entry_reach(ctx, cache, ew).contains(&(pw.0 as i32))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `lock_registered_mcu_inputs` (line 13500): re-anchor consumers outside
    /// their entries' conducting regions, then pre-route every direct
    /// hard-input arc with bounded rip-up negotiation.
    pub fn lock_registered_mcu_inputs(&mut self) -> Result<()> {
        struct Arc {
            net: NetIdx,
            user: CellIdx,
            port: Id,
            flex: i32,
            name: String,
        }
        let mut arcs: Vec<Arc> = Vec::new();
        let mut reach_cache: HashMap<i32, HashSet<i32>> = HashMap::new();
        let (mut n_din, mut n_nonet, mut n_nosrc, mut n_users, mut n_badcell, mut n_notarget) =
            (0, 0, 0, 0, 0, 0);
        {
            let ctx = &self.ctx;
            for din in ctx.cell_list() {
                let dc = ctx.cell(din);
                if dc.ty != ids::MCU_DIN || dc.bel.is_none() {
                    continue;
                }
                n_din += 1;
                let typed_endpoint = mcu_endpoint_intent(ctx, Some(din));
                if typed_endpoint.malformed() {
                    bail!(
                        "agrv2k: MCU input locker rejects malformed typed endpoint '{}': {}",
                        ctx.cell_name(din),
                        typed_endpoint.error
                    );
                }
                if typed_endpoint.active {
                    continue; // router2 owns HWDATA25 after its mandatory first hop
                }
                let name = ctx.cell_name(din).to_string();
                let Some(net) = ctx.get_port(din, ids::DIN) else {
                    n_nonet += 1;
                    continue;
                };
                let source = ctx.bel_pin_wire_checked(dc.bel, ids::DIN)?;
                if source.is_none() {
                    n_nosrc += 1;
                    continue;
                }
                for (_, user) in ctx.net(net).users.iter() {
                    n_users += 1;
                    let uc = ctx.cell(user.cell);
                    if uc.ty != ids::GENERIC_SLICE || uc.bel.is_none() {
                        n_badcell += 1;
                        continue;
                    }
                    let target = ctx.bel_pin_wire_checked(uc.bel, user.port)?;
                    if target.is_none() {
                        n_notarget += 1;
                        continue;
                    }
                    arcs.push(Arc {
                        net,
                        user: user.cell,
                        port: user.port,
                        flex: uphill_cone_size(ctx, target),
                        name: name.clone(),
                    });
                }
            }
        }
        self.ctx.log.info(format!(
            "agrv2k: MCU input scan: {} din, {} no-net, {} no-src, {} users, {} non-slice/unplaced, {} no-pin-wire, {} arcs",
            n_din,
            n_nonet,
            n_nosrc,
            n_users,
            n_badcell,
            n_notarget,
            arcs.len()
        ));
        arcs.sort_by(|a, b| (a.flex, &a.name).cmp(&(b.flex, &b.name)));
        // Phase 1: move every consumer outside one of its entries' conducting
        // regions before any arc locks.
        let mut moved = 0;
        let mut checked: HashSet<CellIdx> = HashSet::new();
        for probe in &arcs {
            if !checked.insert(probe.user) {
                continue;
            }
            let cur = self.ctx.cell(probe.user).bel;
            if self.hard_inputs_reach(&mut reach_cache, probe.user, cur)? {
                continue;
            }
            let mut best = BelId::NONE;
            let mut best_score = 0;
            for b in all_bels(&self.ctx) {
                if self.ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !self.check_bel_avail(b) {
                    continue;
                }
                if !self.hard_inputs_reach(&mut reach_cache, probe.user, b)? {
                    continue;
                }
                let loc = self.ctx.bel_location(b);
                let d = (loc.x - 13).abs() + (loc.y - 9).abs();
                if best.is_none() || d < best_score {
                    best = b;
                    best_score = d;
                }
            }
            if best.is_none() {
                bail!(
                    "agrv2k: no strict-graph slice reachable from {} for consumer '{}'",
                    probe.name,
                    self.ctx.cell_name(probe.user)
                );
            }
            let old = cur;
            self.unbind_bel(old);
            self.bind_bel(best, probe.user, Strength::Locked);
            self.ctx
                .cell_mut(probe.user)
                .attrs
                .insert(ids::AGRV2K_MCU_PINPACKED, Property::from(1));
            moved += 1;
            self.ctx.log.info(format!(
                "agrv2k: re-anchored MCU input consumer '{}' {} -> {} for {}",
                self.ctx.cell_name(probe.user),
                self.ctx.bel_name(old),
                self.ctx.bel_name(best),
                probe.name
            ));
        }
        // Phase 2: seed the arcs, least flexible first, with bounded rip-up
        // negotiation on whole nets.
        let mut net_locked: HashMap<NetIdx, Vec<PipId>> = HashMap::new();
        let mut net_arcs: HashMap<NetIdx, Vec<usize>> = HashMap::new();
        for (i, a) in arcs.iter().enumerate() {
            net_arcs.entry(a.net).or_default().push(i);
        }
        let mut pending: VecDeque<usize> = (0..arcs.len()).collect();
        let mut fails = vec![0; arcs.len()];
        let (mut locked, mut budget) = (0i32, 400i32);
        // `std::unordered_set<const NetInfo *>` iterates by pointer hash, which
        // no run reproduces; blockers are kept in discovery order.
        let arc_bfs = |arch: &Arch,
                       net_locked: &HashMap<NetIdx, Vec<PipId>>,
                       arc: &Arc,
                       permissive: bool,
                       route: &mut Vec<PipId>,
                       blockers: &mut Vec<NetIdx>|
         -> Result<bool> {
            route.clear();
            blockers.clear();
            let ctx = &arch.ctx;
            let drv = ctx.net(arc.net).driver.expect("MCU_DIN driver");
            let source = ctx.bel_pin_wire_checked(ctx.cell(drv.cell).bel, drv.port)?;
            let target = ctx.bel_pin_wire_checked(ctx.cell(arc.user).bel, arc.port)?;
            if source.is_none() || target.is_none() {
                return Ok(false);
            }
            let mut queue = vec![source];
            let mut previous: HashMap<i32, PipId> = HashMap::new();
            previous.insert(source.0 as i32, PipId::NONE);
            let mut head = 0;
            while head < queue.len() && !previous.contains_key(&(target.0 as i32)) {
                for &pip in ctx.dev.pips_downhill(queue[head]) {
                    let dst = ctx.dev.pip(pip).dst;
                    let owner = ctx.bound_wire_net(dst);
                    let foreign = owner.is_some_and(|o| o != arc.net);
                    if foreign {
                        let oi = net_locked.get(&owner.unwrap());
                        if !permissive || oi.is_none_or(|v| v.is_empty()) {
                            continue;
                        }
                    } else if !arch.check_pip_avail_for_net(pip, Some(arc.net)) {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(v) =
                        previous.entry(dst.0 as i32)
                    {
                        v.insert(pip);
                        queue.push(dst);
                    }
                }
                head += 1;
            }
            if !previous.contains_key(&(target.0 as i32)) {
                return Ok(false);
            }
            let mut cursor = target;
            while cursor != source {
                let pip = previous[&(cursor.0 as i32)];
                route.push(pip);
                if let Some(owner) = ctx.bound_wire_net(ctx.dev.pip(pip).dst)
                    && owner != arc.net
                    && !blockers.contains(&owner)
                {
                    blockers.push(owner);
                }
                cursor = ctx.dev.pip(pip).src;
            }
            route.reverse();
            Ok(true)
        };
        while let Some(ai) = pending.pop_front() {
            let arc = &arcs[ai];
            let target = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(arc.user).bel, arc.port)?;
            if target.is_some() && self.ctx.bound_wire_net(target) == Some(arc.net) {
                continue; // already re-locked via a duplicate queue entry
            }
            let mut route: Vec<PipId> = Vec::new();
            let mut blockers: Vec<NetIdx> = Vec::new();
            if arc_bfs(&*self, &net_locked, arc, false, &mut route, &mut blockers)? {
                let drv = self.ctx.net(arc.net).driver.expect("MCU_DIN driver");
                let src_wire = self
                    .ctx
                    .bel_pin_wire_checked(self.ctx.cell(drv.cell).bel, drv.port)?;
                if src_wire.is_some() && self.ctx.bound_wire_net(src_wire).is_none() {
                    self.bind_wire(src_wire, arc.net, Strength::Weak)?;
                }
                for pip in route {
                    // Attach only the new suffix of a shared tree.
                    if self.ctx.bound_wire_net(self.ctx.dev.pip(pip).dst) == Some(arc.net) {
                        continue;
                    }
                    self.bind_pip(pip, arc.net, Strength::Weak)?;
                    locked += 1;
                    net_locked.entry(arc.net).or_default().push(pip);
                }
                continue;
            }
            let arc_permissive =
                arc_bfs(&*self, &net_locked, arc, true, &mut route, &mut blockers)?;
            if !arc_permissive || blockers.is_empty() || {
                fails[ai] += 1;
                fails[ai] >= 25
            } {
                for &bn in &blockers {
                    self.ctx.log.info(format!(
                        "agrv2k: MCU input blocker for {}: net '{}'",
                        arc.name,
                        self.ctx.net_name(bn)
                    ));
                }
                bail!(
                    "agrv2k: no simultaneous strict-graph MCU input route for {} (permissive={} blockers={} fails={} budget={})",
                    arc.name,
                    i32::from(arc_permissive),
                    blockers.len(),
                    fails[ai],
                    budget
                );
            }
            budget -= blockers.len() as i32;
            if budget < 0 {
                bail!(
                    "agrv2k: MCU input arc negotiation exceeded its rip-up budget at {}",
                    arc.name
                );
            }
            for &bn in &blockers {
                let pips = std::mem::take(net_locked.entry(bn).or_default());
                for &pip in &pips {
                    self.unbind_pip(pip)?;
                }
                locked -= pips.len() as i32;
                for &oi2 in net_arcs.entry(bn).or_default().iter() {
                    pending.push_back(oi2);
                }
            }
            pending.push_front(ai);
        }
        if !arcs.is_empty() {
            self.ctx.log.info(format!(
                "agrv2k: pre-routed {} MCU input arc(s) over {} pip(s), {} consumer(s) re-anchored",
                arcs.len(),
                locked,
                moved
            ));
        }
        Ok(())
    }

    /// `bind_exact` of `lock_mcu_dout_corridors`: bind the recorded vendor
    /// corridor of `bit` from `source` to `target`; -1 if it does not apply.
    fn bind_exact_corridor(
        &mut self,
        exact: &HashMap<i32, Vec<String>>,
        bit: i32,
        net: NetIdx,
        source: WireId,
        target: WireId,
    ) -> Result<i32> {
        let Some(nodes) = exact.get(&bit) else {
            return Ok(-1);
        };
        let sw = self.ctx.wire_name(source).to_string();
        let tw = self.ctx.wire_name(target).to_string();
        let mut first = nodes.iter().position(|n| *n == sw);
        // Two vendor buffers use alternate OMUX[3z+0]: bind the qualified
        // internal output-select pip first and continue at the vendor node.
        if first.is_none() {
            let mut s = Scan::new(&sw);
            let parsed = (|| {
                s.lit("X")?;
                let x = s.int()?;
                s.lit("Y")?;
                let y = s.int()?;
                s.lit("_OMUX")?;
                let oi = s.int()?;
                Some((x, y, oi))
            })();
            if let Some((x, y, oi)) = parsed
                && oi % 3 == 2
            {
                let alt = format!("X{x}Y{y}_OMUX{:02}", oi - 2);
                if let Some(ai) = nodes.iter().position(|n| *n == alt) {
                    let bridge = self.ctx.pip_by_name_str(&format!("{sw}.{alt}"));
                    if bridge.is_none() {
                        bail!("agrv2k: missing vendor-output bridge {} -> {}", sw, alt);
                    }
                    self.bind_pip(bridge, net, Strength::Locked)?;
                    first = Some(ai);
                }
            }
        }
        let last = nodes.iter().position(|n| *n == tw);
        let (Some(first), Some(last)) = (first, last) else {
            return Ok(-1);
        };
        if first > last {
            return Ok(-1);
        }
        let mut locked = 0;
        for n in first..last {
            let pn = format!("{}.{}", nodes[n], nodes[n + 1]);
            let pip = self.ctx.pip_by_name_str(&pn);
            if pip.is_none() {
                bail!("agrv2k: exact MCU corridor pip absent: {}", pn);
            }
            if !self.check_pip_avail_for_net(pip, Some(net)) {
                bail!("agrv2k: exact MCU corridor conflict at {}", pn);
            }
            self.bind_pip(pip, net, Strength::Locked)?;
            locked += 1;
        }
        Ok(locked)
    }

    /// `lock_mcu_dout_corridors` (line 13742): route the fabric-to-MCU bus as
    /// one atomic resource, from the recorded vendor corridor when the design
    /// is the exact 32-bit loopback, else by bounded joint allocation.
    pub fn lock_mcu_dout_corridors(&mut self) -> Result<()> {
        let mut addr_mode = false;
        for c in self.ctx.cell_list() {
            let cell = self.ctx.cell(c);
            if cell.ty == ids::MCU_DIN && self.ctx.s(cell.name).contains("haddr") {
                addr_mode = true;
            }
        }
        let mut dout_count = 0;
        for c in self.ctx.cell_list() {
            if self.ctx.cell(c).ty == ids::MCU_DOUT {
                dout_count += 1;
            }
        }
        let mut exact_topology = dout_count == 32;
        for c in self.ctx.cell_list() {
            let ctx = &self.ctx;
            if !exact_topology || ctx.cell(c).ty != ids::MCU_DOUT {
                continue;
            }
            let net = ctx.get_port(c, ids::DOUT);
            let Some(drv) = net.and_then(|n| ctx.net(n).driver) else {
                exact_topology = false;
                break;
            };
            let driver = ctx.cell(drv.cell);
            if driver.ty == ids::GENERIC_SLICE {
                // Only combinational identity buffers fed directly by an
                // MCU_DIN lane belong to the qualified vendor topology.
                let mut has_mcu_input = false;
                for (_, port) in driver.ports.iter() {
                    if port.dir == PortType::In
                        && let Some(pn) = port.net
                        && let Some(pd) = ctx.net(pn).driver
                        && ctx.cell(pd.cell).ty == ids::MCU_DIN
                    {
                        has_mcu_input = true;
                        break;
                    }
                }
                if drv.port == ids::Q || !has_mcu_input {
                    exact_topology = false;
                }
            } else if driver.ty != ids::MCU_DIN {
                exact_topology = false;
            }
        }
        let mut exact: HashMap<i32, Vec<String>> = HashMap::new();
        let mut exact_source_order = LibcxxIntSet::new();
        let mut exact_source: HashMap<i32, i32> = HashMap::new();
        if exact_topology {
            let p = self.path(if addr_mode {
                "mcu_ahb32_addr_corridors.csv"
            } else {
                "mcu_ahb32_corridors.csv"
            });
            if let Some(lines) = getline_lines(&p) {
                for line in lines.iter().skip(1) {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let f = getline_fields(line);
                    if f.len() < 4 {
                        continue;
                    }
                    let bit = to_int(&f[0], -1);
                    let src_col = if addr_mode { 3 } else { 2 };
                    let dst_col = src_col + 1;
                    exact_source_order.insert(bit);
                    exact_source.insert(bit, if addr_mode { to_int(&f[1], -1) } else { bit });
                    let nodes = exact.entry(bit).or_default();
                    if nodes.is_empty() {
                        nodes.push(f[src_col].clone());
                    }
                    if *nodes.last().unwrap() != f[src_col] {
                        bail!(
                            "agrv2k: discontinuous exact MCU corridor for hrdata[{}]",
                            bit
                        );
                    }
                    // The C++ indexes `f[dst_col]` unchecked; a four-field
                    // addr-mode row reads past the end there.
                    nodes.push(f.get(dst_col).cloned().unwrap_or_default());
                }
            }
        }
        let (mut exact_locked, mut exact_nets) = (0, 0);
        if !exact.is_empty() {
            // Prefixes for the five buffered lanes: MCU_DIN root -> slice I[3].
            for din in self.ctx.cell_list() {
                let (ty, bel, name) = {
                    let c = self.ctx.cell(din);
                    (c.ty, c.bel, self.ctx.s(c.name).to_string())
                };
                if ty != ids::MCU_DIN || bel.is_none() {
                    continue;
                }
                let source_bit = parse_after(&name, if addr_mode { "haddr" } else { "hwdata" });
                if source_bit < 0 {
                    continue;
                }
                let Some(net) = self.ctx.get_port(din, ids::DIN) else {
                    continue;
                };
                let users: Vec<PortRef> = self.ctx.net(net).users.iter().map(|(_, u)| *u).collect();
                for u in users {
                    let (uty, ubel) = (self.ctx.cell(u.cell).ty, self.ctx.cell(u.cell).bel);
                    if uty != ids::GENERIC_SLICE || ubel.is_none() {
                        continue;
                    }
                    let source = self.ctx.bel_pin_wire_checked(bel, ids::DIN)?;
                    let target = self.ctx.bel_pin_wire_checked(ubel, u.port)?;
                    for es in exact_source_order.iter().collect::<Vec<_>>() {
                        if exact_source[&es] != source_bit {
                            continue;
                        }
                        let n = self.bind_exact_corridor(&exact, es, net, source, target)?;
                        if n >= 0 {
                            exact_locked += n;
                            exact_nets += 1;
                            break;
                        }
                    }
                }
            }
            // Complete direct lanes, or suffixes from a buffered slice output.
            for dout in self.ctx.cell_list() {
                let (ty, bel, name) = {
                    let c = self.ctx.cell(dout);
                    (c.ty, c.bel, self.ctx.s(c.name).to_string())
                };
                if ty != ids::MCU_DOUT || bel.is_none() {
                    continue;
                }
                let bit = parse_hk(&name);
                let net = self.ctx.get_port(dout, ids::DOUT);
                let Some(net) = net else { continue };
                let Some(drv) = self.ctx.net(net).driver else {
                    continue;
                };
                let dbel = self.ctx.cell(drv.cell).bel;
                if bit < 0 || dbel.is_none() {
                    continue;
                }
                let source = self.ctx.bel_pin_wire_checked(dbel, drv.port)?;
                let target = self.ctx.bel_pin_wire_checked(bel, ids::DOUT)?;
                let n = self.bind_exact_corridor(&exact, bit, net, source, target)?;
                if n >= 0 {
                    exact_locked += n;
                    exact_nets += 1;
                }
            }
            let expected_segments = if addr_mode { 34 } else { 37 };
            if exact_nets == expected_segments {
                self.ctx.log.info(format!(
                    "agrv2k: pre-routed exact vendor AHB32 corridor ({} net segments, {} pips)",
                    exact_nets, exact_locked
                ));
                return Ok(());
            }
            // Do not partially retain an exact route and then mix in BFS.
            if exact_nets != 0 {
                bail!(
                    "agrv2k: incomplete exact AHB32 corridor ({}/{} net segments)",
                    exact_nets,
                    expected_segments
                );
            }
        }
        let mut items: Vec<CorridorItem> = Vec::new();
        for mcu in self.ctx.cell_list() {
            let ctx = &self.ctx;
            let mc = ctx.cell(mcu);
            let response_sink = mc.ty == ids::MCU_AHB_HREADYOUT || mc.ty == ids::MCU_AHB_HRESP;
            if (mc.ty != ids::MCU_DOUT && !response_sink) || mc.bel.is_none() {
                continue;
            }
            let Some(net) = ctx.get_port(mcu, ids::DOUT) else {
                continue;
            };
            let Some(drv) = ctx.net(net).driver else {
                continue;
            };
            if ctx.cell(drv.cell).bel.is_none() {
                continue;
            }
            let source = ctx.bel_pin_wire_checked(ctx.cell(drv.cell).bel, drv.port)?;
            let target = ctx.bel_pin_wire_checked(mc.bel, ids::DOUT)?;
            if source.is_none() || target.is_none() {
                continue;
            }
            let reach = uphill_cone_size(ctx, target);
            let mut lk = -1;
            let lkind = if response_sink {
                McuDoutLane::None
            } else {
                mcu_dout_lane(ctx.cell_name(mcu), &mut lk)
            };
            let lbus = match lkind {
                McuDoutLane::Shaddr => "slave_ahb_haddr",
                McuDoutLane::Shwdata => "slave_ahb_hwdata",
                _ => "hrdata",
            };
            let label = if response_sink {
                if mc.ty == ids::MCU_AHB_HRESP {
                    "hresp".to_string()
                } else {
                    "hreadyout".to_string()
                }
            } else {
                format!("{lbus}[{lk}]")
            };
            items.push(CorridorItem {
                label,
                net,
                source,
                target,
                reach,
            });
        }
        // Least flexible boundary lanes first; the label breaks ties.
        items.sort_by(|a, b| (a.reach, &a.label).cmp(&(b.reach, &b.label)));
        // Bounded joint allocation with corridor rip-up.
        let mut net_item: HashMap<NetIdx, usize> = HashMap::new();
        for (i, it) in items.iter().enumerate() {
            net_item.entry(it.net).or_insert(i);
        }
        let mut locked_pips: Vec<Vec<PipId>> = vec![Vec::new(); items.len()];
        let mut fails = vec![0; items.len()];
        let mut pending: VecDeque<usize> = (0..items.len()).collect();
        let (mut budget, mut locked, mut reanchors_left) = (400i32, 0i32, 48);
        while let Some(ii) = pending.pop_front() {
            let mut route: Vec<PipId> = Vec::new();
            let mut blockers = LibcxxIntSet::new();
            if self.corridor_bfs(
                &items,
                &net_item,
                &locked_pips,
                ii,
                false,
                &mut route,
                &mut blockers,
            ) {
                // A fully pre-locked net never passes through the router,
                // whose legality check needs the source in net->wires.
                let (source, net) = (items[ii].source, items[ii].net);
                if self.ctx.bound_wire_net(source).is_none() {
                    self.bind_wire(source, net, Strength::Locked)?;
                }
                locked_pips[ii].clear();
                for pip in route {
                    // Bind and record only the new suffix of a shared tree.
                    if self.ctx.bound_wire_net(self.ctx.dev.pip(pip).dst) == Some(net) {
                        continue;
                    }
                    self.bind_pip(pip, net, Strength::Locked)?;
                    locked += 1;
                    locked_pips[ii].push(pip);
                }
                // fails deliberately NOT reset here (livelock evidence).
                self.ctx.log.info(format!(
                    "agrv2k: pre-routed {} over {} strict pip(s)",
                    items[ii].label,
                    locked_pips[ii].len()
                ));
                continue;
            }
            let permissive_ok = self.corridor_bfs(
                &items,
                &net_item,
                &locked_pips,
                ii,
                true,
                &mut route,
                &mut blockers,
            );
            fails[ii] += 1;
            if fails[ii] >= 8 || !permissive_ok || blockers.is_empty() {
                let mut swap_rips = LibcxxIntSet::new();
                if reanchors_left > 0
                    && self.reanchor_corridor_driver(
                        &mut items,
                        &net_item,
                        &locked_pips,
                        ii,
                        &mut swap_rips,
                    )?
                {
                    reanchors_left -= 1;
                    fails[ii] = 0;
                    blockers.assign(&swap_rips); // fall through to the shared rip path
                } else {
                    if !permissive_ok || blockers.is_empty() {
                        bail!(
                            "agrv2k: no simultaneous strict-graph MCU corridor for {}",
                            items[ii].label
                        );
                    }
                    bail!(
                        "agrv2k: MCU corridor livelock at {} with no alternative anchor",
                        items[ii].label
                    );
                }
            }
            budget -= blockers.len() as i32;
            if budget < 0 {
                bail!(
                    "agrv2k: joint MCU corridor allocation exceeded its rip-up budget at {}",
                    items[ii].label
                );
            }
            for bi in blockers.iter().collect::<Vec<_>>() {
                let bi = bi as usize;
                let pips = std::mem::take(&mut locked_pips[bi]);
                for &pip in &pips {
                    self.unbind_pip(pip)?;
                }
                locked -= pips.len() as i32;
                pending.push_back(bi);
                self.ctx.log.info(format!(
                    "agrv2k: ripped up {} to free a blocked MCU corridor approach",
                    items[bi].label
                ));
            }
            pending.push_front(ii);
        }
        if !items.is_empty() {
            self.ctx.log.info(format!(
                "agrv2k: pre-routed {} full-width MCU corridor pip(s)",
                locked
            ));
        }
        Ok(())
    }

    /// `corridor_bfs` of `lock_mcu_dout_corridors`: shortest strict path;
    /// `permissive` admits wires of other locked corridors, whose items become
    /// the blockers.
    #[allow(clippy::too_many_arguments)]
    fn corridor_bfs(
        &self,
        items: &[CorridorItem],
        net_item: &HashMap<NetIdx, usize>,
        locked_pips: &[Vec<PipId>],
        ii: usize,
        permissive: bool,
        route: &mut Vec<PipId>,
        blockers: &mut LibcxxIntSet,
    ) -> bool {
        route.clear();
        blockers.clear();
        let ctx = &self.ctx;
        let item = &items[ii];
        let mut queue = vec![item.source];
        let mut previous: HashMap<i32, PipId> = HashMap::new();
        previous.insert(item.source.0 as i32, PipId::NONE);
        let mut head = 0;
        while head < queue.len() && !previous.contains_key(&(item.target.0 as i32)) {
            for &pip in ctx.dev.pips_downhill(queue[head]) {
                let dst = ctx.dev.pip(pip).dst;
                let wire_owner = ctx.bound_wire_net(dst);
                let foreign = wire_owner.is_some_and(|o| o != item.net);
                if foreign {
                    // Only another locked corridor is negotiable.
                    let oi = net_item.get(&wire_owner.unwrap());
                    if !permissive || oi.is_none_or(|&i| locked_pips[i].is_empty()) {
                        continue;
                    }
                } else if !self.check_pip_avail_for_net(pip, Some(item.net)) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(v) = previous.entry(dst.0 as i32) {
                    v.insert(pip);
                    queue.push(dst);
                }
            }
            head += 1;
        }
        if !previous.contains_key(&(item.target.0 as i32)) {
            return false;
        }
        let mut cursor = item.target;
        while cursor != item.source {
            let pip = previous[&(cursor.0 as i32)];
            route.push(pip);
            if let Some(o) = ctx.bound_wire_net(ctx.dev.pip(pip).dst)
                && o != item.net
            {
                blockers.insert(net_item[&o] as i32);
            }
            cursor = ctx.dev.pip(pip).src;
        }
        route.reverse();
        true
    }

    /// `reanchor` of `lock_mcu_dout_corridors`: move a livelocked lane's
    /// driver to an available slice that reaches its sink now, disturbing the
    /// fewest locked corridors; `rips` receives those corridors.
    fn reanchor_corridor_driver(
        &mut self,
        items: &mut [CorridorItem],
        net_item: &HashMap<NetIdx, usize>,
        locked_pips: &[Vec<PipId>],
        ii: usize,
        rips: &mut LibcxxIntSet,
    ) -> Result<bool> {
        let (item_net, item_target) = (items[ii].net, items[ii].target);
        let Some(drv_ref) = self.ctx.net(item_net).driver else {
            return Ok(false);
        };
        let drv = drv_ref.cell;
        {
            let dc = self.ctx.cell(drv);
            if dc.ty != ids::GENERIC_SLICE || dc.bel.is_none() {
                return Ok(false);
            }
            // Direct-D feedback is a complete characterized site footprint.
            if dc.attrs.contains_key(&ids::AGRV2K_DIRECT_D_FEEDBACK) {
                return Ok(false);
            }
        }
        let ctx = &self.ctx;
        // Uphill reach from the sink; wires of other locked corridors are
        // negotiable, any other binding stays a hard wall.
        let mut reach: HashMap<i32, i32> = HashMap::new();
        let mut pred: HashMap<i32, WireId> = HashMap::new();
        let mut q = vec![item_target];
        reach.insert(item_target.0 as i32, 0);
        let mut h = 0;
        while h < q.len() {
            for &pip in ctx.dev.pips_uphill(q[h]) {
                let src = ctx.dev.pip(pip).src;
                if let Some(own) = ctx.bound_wire_net(src)
                    && own != item_net
                {
                    let oi = net_item.get(&own);
                    if oi.is_none_or(|&i| locked_pips[i].is_empty()) {
                        continue;
                    }
                }
                let next = reach[&(q[h].0 as i32)] + 1;
                if let std::collections::hash_map::Entry::Vacant(v) = reach.entry(src.0 as i32) {
                    v.insert(next);
                    pred.insert(src.0 as i32, q[h]);
                    q.push(src);
                }
            }
            h += 1;
        }
        let path_owners = |from: WireId, owners: &mut LibcxxIntSet| -> bool {
            owners.clear();
            let mut w = from;
            while w != item_target {
                if let Some(own) = ctx.bound_wire_net(w)
                    && own != item_net
                    && let Some(&oi) = net_item.get(&own)
                {
                    owners.insert(oi as i32);
                }
                let Some(&p) = pred.get(&(w.0 as i32)) else {
                    return false;
                };
                w = p;
            }
            true
        };
        let mut hard_ins: Vec<(WireId, Id)> = Vec::new();
        for (&pname, port) in ctx.cell(drv).ports.iter() {
            let (PortType::In, Some(pn)) = (port.dir, port.net) else {
                continue;
            };
            let Some(pd) = ctx.net(pn).driver else {
                continue;
            };
            if ctx.cell(pd.cell).ty != ids::MCU_DIN {
                continue;
            }
            let din_bel = ctx.cell(pd.cell).bel;
            if din_bel.is_none() {
                return Ok(false);
            }
            hard_ins.push((ctx.bel_pin_wire_checked(din_bel, pd.port)?, pname));
        }
        let reaches_downhill = |source: WireId, sink: WireId| -> bool {
            if source.is_none() || sink.is_none() {
                return false;
            }
            let mut seen: HashSet<i32> = HashSet::from([source.0 as i32]);
            let mut qq = vec![source];
            let mut h = 0;
            while h < qq.len() {
                if qq[h] == sink {
                    return true;
                }
                for &pip in ctx.dev.pips_downhill(qq[h]) {
                    let dst = ctx.dev.pip(pip).dst;
                    if ctx.bound_wire_net(dst).is_some() {
                        continue;
                    }
                    if seen.insert(dst.0 as i32) {
                        qq.push(dst);
                    }
                }
                h += 1;
            }
            false
        };
        let mut taken_sources: HashSet<i32> = HashSet::new();
        for (oi, other) in items.iter().enumerate() {
            if oi != ii && other.source.is_some() {
                taken_sources.insert(other.source.0 as i32);
            }
        }
        let out_port = drv_ref.port;
        let mut best = BelId::NONE;
        let mut best_score = 0;
        let mut best_owners = LibcxxIntSet::new();
        let mut owners = LibcxxIntSet::new();
        for b in all_bels(ctx) {
            if ctx.dev.bel(b).ty != ids::GENERIC_SLICE || !self.check_bel_avail(b) {
                continue;
            }
            let ow = ctx.bel_pin_wire_checked(b, out_port)?;
            let ri = if ow.is_none() {
                None
            } else {
                reach.get(&(ow.0 as i32)).copied()
            };
            let Some(ri) = ri else { continue };
            if taken_sources.contains(&(ow.0 as i32)) {
                continue;
            }
            let mut ok = true;
            for hi in &hard_ins {
                if !reaches_downhill(hi.0, ctx.bel_pin_wire_checked(b, hi.1)?) {
                    ok = false;
                    break;
                }
            }
            if !ok || !path_owners(ow, &mut owners) {
                continue;
            }
            // Fewest disturbed corridors, then electrically shortest.
            let score = owners.len() as i32 * 1000 + ri;
            if best.is_none() || score < best_score {
                best = b;
                best_score = score;
                best_owners.assign(&owners);
            }
        }
        if best.is_none() {
            return Ok(false);
        }
        let old = self.ctx.cell(drv).bel;
        self.unbind_bel(old);
        self.bind_bel(best, drv, Strength::Locked);
        let new_source = self.ctx.bel_pin_wire_checked(best, out_port)?;
        for it2 in items.iter_mut() {
            if it2.net == item_net {
                it2.source = new_source;
            }
        }
        rips.assign(&best_owners);
        self.ctx.log.info(format!(
            "agrv2k: re-anchored {} driver {} -> {} at corridor lock ({} corridor rip(s))",
            items[ii].label,
            self.ctx.bel_name(old),
            self.ctx.bel_name(best),
            rips.len()
        ));
        Ok(true)
    }

    /// `lock_route_through_inputs` (line 16397): lock an explicitly requested
    /// route-through onto its exact characterized final edge, routing the
    /// prefix strictly.
    pub fn lock_route_through_inputs(&mut self) -> Result<()> {
        let mut locked = 0;
        let site_read_paths = self.ctx.env.is_set("AGRV2K_BRAM_SITE_READ_PATHS");
        for c in self.ctx.cell_list() {
            let (ty, bel) = (self.ctx.cell(c).ty, self.ctx.cell(c).bel);
            if ty != ids::GENERIC_SLICE
                || bel.is_none()
                || !self
                    .ctx
                    .cell(c)
                    .attrs
                    .contains_key(&ids::AGRV2K_ROUTE_THROUGH)
            {
                continue;
            }
            let loc = self.ctx.bel_location(bel);
            let edge = if loc.x == 14 && loc.y == 4 && loc.z == 5 {
                "X14Y4_RMUX22.X14Y4_IMUX20"
            } else if loc.x == 14 && loc.y == 8 && loc.z == 8 {
                "X15Y8_RMUX00.X14Y8_IMUX32"
            } else if loc.x == 14 && loc.y == 4 && loc.z == 0 {
                "X14Y4_RMUX71.X14Y4_IMUX03"
            } else if loc.x == 14 && loc.y == 7 && loc.z == 3 {
                "X14Y7_RMUX47.X14Y7_IMUX15"
            } else if site_read_paths && loc.x == 14 && loc.y == 9 && loc.z == 9 {
                "X14Y9_RMUX41.X14Y9_IMUX39"
            } else if site_read_paths && loc.x == 14 && loc.y == 8 && loc.z == 14 {
                "X14Y8_RMUX47.X14Y8_IMUX59"
            } else if site_read_paths && loc.x == 14 && loc.y == 5 && loc.z == 7 {
                "X14Y5_RMUX41.X14Y5_IMUX31"
            } else if site_read_paths && loc.x == 14 && loc.y == 5 && loc.z == 4 {
                "X14Y5_RMUX41.X14Y5_IMUX19"
            } else if site_read_paths && loc.x == 14 && loc.y == 4 && loc.z == 3 {
                "X14Y4_RMUX47.X14Y4_IMUX15"
            } else {
                bail!(
                    "agrv2k: no characterized route-through edge for {}",
                    self.ctx.bel_name(bel)
                );
            };

            let final_pip = self.ctx.pip_by_name_str(edge);
            if final_pip.is_none() {
                bail!(
                    "agrv2k: characterized route-through pip is absent: {}",
                    edge
                );
            }
            let prefix_target = self.ctx.dev.pip(final_pip).src;
            let input_target = self.ctx.dev.pip(final_pip).dst;
            let mut net: Option<NetIdx> = None;
            for (&pname, port) in self.ctx.cell(c).ports.iter() {
                if self.ctx.bel_pin_wire_checked(bel, pname)? == input_target {
                    net = port.net;
                    break;
                }
            }
            let Some(net) = net.filter(|&n| self.ctx.net(n).driver.is_some()) else {
                bail!(
                    "agrv2k: characterized route-through {} has no driven input net",
                    self.ctx.cell_name(c)
                );
            };
            let drv = self.ctx.net(net).driver.unwrap();
            let dbel = self.ctx.cell(drv.cell).bel;
            if dbel.is_none() {
                continue; // route-through input driver unplaced (deferred): router2 negotiates it
            }
            let source = self.ctx.bel_pin_wire_checked(dbel, drv.port)?;
            let experimental_control = site_read_paths
                && ((loc.x == 14 && loc.y == 9 && loc.z == 9)
                    || (loc.x == 14 && loc.y == 8 && loc.z == 14)
                    || (loc.x == 14 && loc.y == 5 && (loc.z == 4 || loc.z == 7))
                    || (loc.x == 14 && loc.y == 4 && loc.z == 3));
            let mut experimental_edges: HashSet<String> = HashSet::new();
            if experimental_control {
                let Some(data_dir) = self.ctx.env.get("AGRV2K_DATA") else {
                    bail!("agrv2k: experimental BRAM-control route-through has no AGRV2K_DATA");
                };
                let lines = getline_lines(&format!("{data_dir}/bram_site_read_paths.csv"))
                    .unwrap_or_default();
                for line in lines.iter().skip(1) {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let f = getline_fields(line);
                    if f.len() >= 6 && (f[0] == "hready" || f[0] == "hwrite") {
                        experimental_edges.insert(format!("{}.{}", f[4], f[5]));
                    }
                }
            }
            let mut queue = vec![source];
            let mut previous: HashMap<i32, PipId> = HashMap::new();
            previous.insert(source.0 as i32, PipId::NONE);
            let mut head = 0;
            while head < queue.len() && !previous.contains_key(&(prefix_target.0 as i32)) {
                for &pip in self.ctx.dev.pips_downhill(queue[head]) {
                    if pip == final_pip || !self.check_pip_avail_for_net(pip, Some(net)) {
                        continue;
                    }
                    if experimental_control && !experimental_edges.contains(self.ctx.pip_name(pip))
                    {
                        continue;
                    }
                    let dst = self.ctx.dev.pip(pip).dst;
                    if self.ctx.bound_wire_net(dst).is_some_and(|o| o != net) {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(v) =
                        previous.entry(dst.0 as i32)
                    {
                        v.insert(pip);
                        queue.push(dst);
                    }
                }
                head += 1;
            }
            if !previous.contains_key(&(prefix_target.0 as i32)) {
                bail!(
                    "agrv2k: no strict prefix route for characterized route-through {}",
                    self.ctx.cell_name(c)
                );
            }
            let mut route: Vec<PipId> = Vec::new();
            let mut cursor = prefix_target;
            while cursor != source {
                let pip = previous[&(cursor.0 as i32)];
                route.push(pip);
                cursor = self.ctx.dev.pip(pip).src;
            }
            route.reverse();
            if self.ctx.bound_wire_net(source).is_none() {
                self.bind_wire(source, net, Strength::Locked)?;
            }
            for pip in route {
                if self.ctx.bound_wire_net(self.ctx.dev.pip(pip).dst) == Some(net) {
                    continue;
                }
                self.bind_pip(pip, net, Strength::Locked)?;
                locked += 1;
            }
            if self.ctx.bound_wire_net(input_target) != Some(net) {
                if !self.check_pip_avail_for_net(final_pip, Some(net)) {
                    bail!(
                        "agrv2k: characterized route-through final edge conflicts: {}",
                        edge
                    );
                }
                self.bind_pip(final_pip, net, Strength::Locked)?;
                locked += 1;
            }
        }
        if locked != 0 {
            self.ctx.log.info(format!(
                "agrv2k: pre-routed characterized route-through inputs over {} pip(s)",
                locked
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Iteration orders printed by libc++ (Apple clang, this SDK) for the same
    /// operation sequences.
    #[test]
    fn libcxx_unordered_set_order() {
        let mut s = LibcxxIntSet::new();
        for k in [7, 3, 12, 5, 9, 1, 30, 22] {
            s.insert(k);
        }
        assert_eq!(s.iter().collect::<Vec<_>>(), LIBCXX_INSERT_ORDER);
        s.clear();
        for k in [4, 15, 2] {
            s.insert(k);
        }
        assert_eq!(s.iter().collect::<Vec<_>>(), LIBCXX_AFTER_CLEAR);
        let mut t = LibcxxIntSet::new();
        t.insert(100);
        t.insert(1);
        t.assign(&s);
        assert_eq!(t.iter().collect::<Vec<_>>(), LIBCXX_ASSIGNED);
        let mut u = LibcxxIntSet::new();
        u.assign(&s);
        assert_eq!(u.iter().collect::<Vec<_>>(), LIBCXX_ASSIGNED_FRESH);
    }

    #[test]
    fn libcxx_heap_tie_order() {
        let mut pq = LibcxxHeap::new(|a: &(i32, i32), b: &(i32, i32)| a.0 > b.0);
        let mut out = Vec::new();
        for (i, c) in [3, 1, 2, 1, 3, 1, 2, 2, 1, 3].into_iter().enumerate() {
            pq.push((c, i as i32));
            if i % 3 == 2 {
                out.push(pq.pop().unwrap().1);
            }
        }
        while let Some((_, i)) = pq.pop() {
            out.push(i);
        }
        assert_eq!(out, LIBCXX_HEAP_ORDER);
    }

    #[test]
    fn getline_field_split() {
        assert_eq!(getline_fields(""), Vec::<String>::new());
        assert_eq!(getline_fields("a,b,"), vec!["a", "b"]);
        assert_eq!(getline_fields("a,,"), vec!["a", ""]);
        assert_eq!(getline_fields(",a"), vec!["", "a"]);
    }

    #[test]
    fn partial_xy_scan() {
        let (mut x, mut y) = (13, 9);
        assert_eq!(scan_xy("X5", &mut x, &mut y), 1);
        assert_eq!((x, y), (5, 9));
        assert_eq!(scan_xy("X14Y8", &mut x, &mut y), 2);
        assert_eq!((x, y), (14, 8));
    }

    const LIBCXX_INSERT_ORDER: &[i32] = &[22, 30, 9, 5, 3, 1, 12, 7];
    const LIBCXX_AFTER_CLEAR: &[i32] = &[2, 15, 4];
    const LIBCXX_ASSIGNED: &[i32] = &[4, 15, 2];
    const LIBCXX_ASSIGNED_FRESH: &[i32] = &[4, 15, 2];
    const LIBCXX_HEAP_ORDER: &[i32] = &[1, 3, 5, 8, 6, 7, 2, 0, 9, 4];
}
