use super::*;

/// `conduct` of `pack_condplace`: same tile, or a proven directed hop.
fn conduct(tile_adj: &HashMap<i32, HashSet<i32>>, source: i32, sink: i32) -> bool {
    source == sink || tile_adj.get(&source).is_some_and(|s| s.contains(&sink))
}

/// The conducting successors of tile `t`, ascending (see the module note).
fn sorted_successors(tile_adj: &HashMap<i32, HashSet<i32>>, t: i32) -> Vec<i32> {
    let mut v: Vec<i32> = tile_adj
        .get(&t)
        .map(|s| s.iter().copied().collect())
        .unwrap_or_default();
    v.sort_unstable();
    v
}

fn tile_dist(a: i32, b: i32) -> i32 {
    ((a >> 8) - (b >> 8)).abs() + ((a & 0xff) - (b & 0xff)).abs()
}

/// `McuConePref` of `pack_condplace`.
#[derive(Clone, Copy, Debug)]
struct McuConePref {
    row: i32,
    depth: i32,
}

/// `McuPackingGroup` of `pack_condplace`.
#[derive(Clone, Debug)]
struct McuPackingGroup {
    members: Vec<CellIdx>,
    carry_atomic: bool,
    atomic_count: i32,
}

/// One bound inter-tile arc of `tile_has_reaching_slot`.
struct ReachArc {
    out: bool,
    far: WireId,
    port: crate::id::Id,
}

static NO_CELLS: BTreeSet<CellIdx> = BTreeSet::new();

/// The state the lambdas of `pack_condplace` share.
#[derive(Default)]
struct CondPlace {
    exit: i32,
    bram_approach: i32,
    tile_pred: HashMap<i32, BTreeSet<i32>>,
    cand: Vec<i32>,
    cells: Vec<CellIdx>,
    deps: HashMap<CellIdx, BTreeSet<CellIdx>>,
    indeps: HashMap<CellIdx, BTreeSet<CellIdx>>,
    exitdrv: BTreeSet<CellIdx>,
    bramadj: BTreeSet<CellIdx>,
    iopref: HashMap<CellIdx, i32>,
    mcu_pref: HashMap<CellIdx, McuConePref>,
    typed_odd_slots: bool,
    dense_mcu_odd: bool,
    cap: i32,
    compact_maxd: i32,
    compact_anchor: i32,
    assign: HashMap<CellIdx, i32>,
    occ: HashMap<i32, i32>,
    occ_comb: HashMap<i32, i32>,
    slot_bels: HashMap<i32, Vec<BelId>>,
    slot_mask_cache: HashMap<i32, u32>,
    output_reach_cache: HashMap<i32, HashSet<i32>>,
    output_broad: HashSet<i32>,
    tile_reach_cache: HashMap<(i32, CellIdx), bool>,
    local_reach_cache: HashMap<(i32, i32), bool>,
    budget: i64,
}

/// Whether every cell's slot mask can take a distinct slot (Kuhn's
/// augmenting-path matching, `slots_fit`'s `augment`).
pub(super) fn slot_masks_match(masks: &[u32]) -> bool {
    fn augment(masks: &[u32], owner: &mut [i32; 16], cell: usize, seen: &mut u32) -> bool {
        for z in 0..16 {
            let bit = 1u32 << z;
            if masks[cell] & bit == 0 || *seen & bit != 0 {
                continue;
            }
            *seen |= bit;
            if owner[z] < 0 || augment(masks, owner, owner[z] as usize, seen) {
                owner[z] = cell as i32;
                return true;
            }
        }
        false
    }
    let mut owner = [-1i32; 16];
    for i in 0..masks.len() {
        let mut seen = 0u32;
        if !augment(masks, &mut owner, i, &mut seen) {
            return false;
        }
    }
    true
}

impl CondPlace {
    fn deps(&self, c: CellIdx) -> &BTreeSet<CellIdx> {
        self.deps.get(&c).unwrap_or(&NO_CELLS)
    }

    fn indeps(&self, c: CellIdx) -> &BTreeSet<CellIdx> {
        self.indeps.get(&c).unwrap_or(&NO_CELLS)
    }

    fn reaches_exit(&self, arch: &Arch, t: i32) -> bool {
        conduct(&arch.ua.tile_adj, t, self.exit)
    }

    fn is_combinational(ctx: &Ctx, ci: CellIdx) -> bool {
        ff_used(ctx, ci) == 0
    }

    fn available_slot_cap(&self, ctx: &Ctx, t: i32, ci: CellIdx) -> i32 {
        let x15y12 = (t >> 8) == 15 && (t & 0xff) == 12;
        if self.dense_mcu_odd || self.typed_odd_slots {
            return if Self::is_combinational(ctx, ci) && x15y12 {
                15
            } else {
                16
            };
        }
        if !Self::is_combinational(ctx, ci) {
            return 8; // a registered cell may use every even slot, including X15Y12_SLICE4
        }
        if x15y12 { 7 } else { 8 }
    }

    /// `slot_mask`: the slots of tile `t` whose data pins `ci` can use.
    fn slot_mask(&mut self, arch: &Arch, ci: CellIdx, t: i32) -> u32 {
        let ctx = &arch.ctx;
        let comb = Self::is_combinational(ctx, ci);
        let mut shape = if comb { 16 } else { 0 };
        for (pin, &port) in LUT_INPUTS.iter().enumerate() {
            if ctx.get_port(ci, port).is_some() {
                shape |= 1 << pin;
            }
        }
        let key = (t << 5) | shape;
        if let Some(&known) = self.slot_mask_cache.get(&key) {
            return known;
        }
        let bels = self.slot_bels.entry(t).or_default();
        if bels.is_empty() {
            for z in 0..16 {
                bels.push(bel_by_name_asserted(ctx, &slice_bel_name(t, z)));
            }
        }
        let mut mask = 0u32;
        for z in 0..16 {
            if bels[z].is_none() || (comb && (t >> 8) == 15 && (t & 0xff) == 12 && z == 4) {
                continue;
            }
            if slice_data_inputs_have_ingress(arch, ci, bels[z], false) {
                mask |= 1 << z;
            }
        }
        self.slot_mask_cache.insert(key, mask);
        mask
    }

    /// `slots_fit`: the unbound cells assigned to `t` (plus `extra`, minus
    /// `reserved_cell`, with `reserved_bel` taken) still match distinct slots.
    fn slots_fit(
        &mut self,
        arch: &Arch,
        extra: Option<CellIdx>,
        t: i32,
        reserved_cell: Option<CellIdx>,
        reserved_bel: BelId,
    ) -> bool {
        if !self.typed_odd_slots {
            return true;
        }
        let ctx = &arch.ctx;
        let mut members = Vec::new();
        if let Some(e) = extra
            && extra != reserved_cell
            && ctx.cell(e).bel.is_none()
        {
            members.push(e);
        }
        for (&cell, &tile) in &self.assign {
            if tile == t
                && Some(cell) != extra
                && Some(cell) != reserved_cell
                && ctx.cell(cell).bel.is_none()
            {
                members.push(cell);
            }
        }
        let mut masks: Vec<u32> = members
            .into_iter()
            .map(|c| self.slot_mask(arch, c, t))
            .collect();
        if masks.is_empty() {
            return true;
        }
        let mut free_slots = 0u32;
        let bels = &self.slot_bels[&t];
        for z in 0..16 {
            if bels[z].is_some() && bels[z] != reserved_bel && arch.check_bel_avail(bels[z]) {
                free_slots |= 1 << z;
            }
        }
        for mask in &mut masks {
            *mask &= free_slots;
            if *mask == 0 {
                return false;
            }
        }
        masks.sort_unstable();
        slot_masks_match(&masks)
    }

    /// `output_reach_ok`: the downhill reach of `source`, capped at 4096 wires
    /// (a broader output is optimistically accepted).
    fn output_reach_ok(&mut self, ctx: &Ctx, source: WireId, target: WireId) -> bool {
        if source.is_none() || target.is_none() {
            return false;
        }
        let si = source.index() as i32;
        if self.output_broad.contains(&si) {
            return true;
        }
        if !self.output_reach_cache.contains_key(&si) {
            let mut seen: HashSet<i32> = HashSet::from([si]);
            let mut queue = vec![source];
            let mut head = 0;
            while head < queue.len() {
                for &pip in ctx.dev.pips_downhill(queue[head]) {
                    let dst = ctx.dev.pip(pip).dst;
                    if seen.insert(dst.index() as i32) {
                        queue.push(dst);
                    }
                    if seen.len() > 4096 {
                        self.output_broad.insert(si);
                        return true;
                    }
                }
                head += 1;
            }
            self.output_reach_cache.insert(si, seen);
        }
        self.output_reach_cache[&si].contains(&(target.index() as i32))
    }

    /// `tile_has_reaching_slot`: tile `t` offers a free slot from which every
    /// bound inter-tile producer/consumer arc of `ci` stays reachable.
    fn tile_has_reaching_slot(&mut self, arch: &Arch, ci: CellIdx, t: i32) -> bool {
        let ctx = &arch.ctx;
        let mut arcs = Vec::new();
        for (&name, port) in ctx.cell(ci).ports.iter() {
            let Some(net) = port.net else { continue };
            if name == ids::CLK {
                continue;
            }
            let n = ctx.net(net);
            if port.dir == PortType::In
                && let Some(d) = n.driver
                && ctx.cell(d.cell).bel.is_some()
                && ctx.cell(d.cell).ty == ids::GENERIC_SLICE
            {
                let other = ctx.bel_location(ctx.cell(d.cell).bel);
                if tkey(other.x, other.y) != t {
                    arcs.push(ReachArc {
                        out: false,
                        far: ctx.dev.bel_pin_wire(ctx.cell(d.cell).bel, d.port),
                        port: name,
                    });
                }
            }
            if port.dir == PortType::Out {
                for (_, user) in n.users.iter() {
                    let u = ctx.cell(user.cell);
                    if u.bel.is_none() || u.ty != ids::GENERIC_SLICE || user.port == ids::CLK {
                        continue;
                    }
                    let other = ctx.bel_location(u.bel);
                    if tkey(other.x, other.y) != t {
                        arcs.push(ReachArc {
                            out: true,
                            far: ctx.dev.bel_pin_wire(u.bel, user.port),
                            port: name,
                        });
                    }
                }
            }
        }
        if arcs.is_empty() {
            return true;
        }
        let key = (t, ci);
        if let Some(&cached) = self.tile_reach_cache.get(&key) {
            return cached;
        }
        let mut ok = false;
        let mut z = 0;
        while z < 16 && !ok {
            let b = bel_by_name_asserted(ctx, &slice_bel_name(t, z));
            z += 1;
            if b.is_none() || !arch.check_bel_avail(b) {
                continue;
            }
            let mut all = true;
            for arc in &arcs {
                let here = ctx.dev.bel_pin_wire(b, arc.port);
                let reached = if arc.out {
                    self.output_reach_ok(ctx, here, arc.far)
                } else {
                    self.output_reach_ok(ctx, arc.far, here)
                };
                if !reached {
                    all = false;
                    break;
                }
            }
            ok = all;
        }
        self.tile_reach_cache.insert(key, ok);
        ok
    }

    /// `feasible`: the exact embedder's per-tile admission.
    fn feasible(&mut self, arch: &Arch, ci: CellIdx, t: i32) -> bool {
        let ctx = &arch.ctx;
        if !arch.ua.slice_tiles.contains(&t) {
            return false; // neighbour tiles from tile_adj may be bel-less (BRAM/IO columns)
        }
        if *self.occ.entry(t).or_insert(0) >= self.cap {
            return false;
        }
        if !self.slots_fit(arch, Some(ci), t, None, BelId::NONE) {
            return false;
        }
        if Self::is_combinational(ctx, ci)
            && *self.occ_comb.entry(t).or_insert(0) >= self.available_slot_cap(ctx, t, ci)
        {
            return false;
        }
        if self.exitdrv.contains(&ci) && !self.reaches_exit(arch, t) {
            return false;
        }
        if !self.tile_has_reaching_slot(arch, ci, t) {
            return false;
        }
        if self.compact_maxd > 0
            && self.compact_anchor >= 0
            && tile_dist(t, self.compact_anchor) > self.compact_maxd
        {
            return false; // keep this cell inside the design's bounding box
        }
        // BRAM-adjacent cells are biased by candidate order, not rejected.
        let tile_adj = &arch.ua.tile_adj;
        for d in self.deps(ci) {
            if let Some(&a) = self.assign.get(d)
                && !conduct(tile_adj, t, a)
            {
                return false;
            }
        }
        for dr in self.indeps(ci) {
            if let Some(&a) = self.assign.get(dr)
                && !conduct(tile_adj, a, t)
            {
                return false;
            }
        }
        true
    }

    /// `place`: the bounded-backtracking exact embedder.
    fn place(&mut self, arch: &Arch, i: usize) -> bool {
        if i == self.cells.len() {
            return true;
        }
        self.budget -= 1;
        if self.budget < 0 {
            return false; // node cap hit -> fail gracefully (never hang)
        }
        let ci = self.cells[i];
        let tile_adj = &arch.ua.tile_adj;
        let mut pref: Vec<i32> = Vec::new();
        let mut seen: BTreeSet<i32> = BTreeSet::new();
        let mut addpref = |t: i32| {
            if t >= 0 && seen.insert(t) {
                pref.push(t);
            }
        };
        if self.bramadj.contains(&ci) {
            // BRAM-adjacent: the approach tile and its conducting neighbours first.
            addpref(self.bram_approach);
            for n in sorted_successors(tile_adj, self.bram_approach) {
                addpref(n);
            }
        }
        if let Some(&ip) = self.iopref.get(&ci) {
            addpref(ip);
            for n in sorted_successors(tile_adj, ip) {
                addpref(n);
            }
        }
        if let Some(mp) = self.mcu_pref.get(&ci) {
            let px = 20.min(14 + (mp.depth + 1) / 2);
            addpref(tkey(px, mp.row));
        }
        for d in self.deps(ci) {
            if let Some(&a) = self.assign.get(d) {
                addpref(a);
                if let Some(preds) = self.tile_pred.get(&a) {
                    for &n in preds {
                        addpref(n);
                    }
                }
            }
        }
        for dr in self.indeps(ci) {
            if let Some(&a) = self.assign.get(dr) {
                addpref(a);
                for n in sorted_successors(tile_adj, a) {
                    addpref(n);
                }
            }
        }
        for &t in &self.cand {
            addpref(t);
        }
        for t in pref {
            if !self.feasible(arch, ci, t) {
                continue;
            }
            self.assign.insert(ci, t);
            *self.occ.entry(t).or_insert(0) += 1;
            let ci_comb = Self::is_combinational(&arch.ctx, ci);
            if ci_comb {
                *self.occ_comb.entry(t).or_insert(0) += 1;
            }
            if i == 0 {
                self.compact_anchor = t; // anchor the bounding box on the first (exit-driver) cell
            }
            if self.place(arch, i + 1) {
                return true;
            }
            self.assign.remove(&ci);
            *self.occ.entry(t).or_insert(0) -= 1;
            if ci_comb {
                *self.occ_comb.entry(t).or_insert(0) -= 1;
            }
            if i == 0 {
                self.compact_anchor = -1;
            }
        }
        false
    }

    /// `wire_reaches`: an uncapped downhill search, cached per wire pair.
    fn wire_reaches(&mut self, ctx: &Ctx, source: WireId, target: WireId) -> bool {
        if source.is_none() || target.is_none() {
            return false;
        }
        let key = (source.index() as i32, target.index() as i32);
        if let Some(&cached) = self.local_reach_cache.get(&key) {
            return cached;
        }
        let mut seen: HashSet<i32> = HashSet::from([source.index() as i32]);
        let mut queue = vec![source];
        let mut found = source == target;
        let mut head = 0;
        while head < queue.len() && !found {
            for &pip in ctx.dev.pips_downhill(queue[head]) {
                let next = ctx.dev.pip(pip).dst;
                if next == target {
                    found = true;
                    break;
                }
                if seen.insert(next.index() as i32) {
                    queue.push(next);
                }
            }
            head += 1;
        }
        self.local_reach_cache.insert(key, found);
        found
    }

    /// `preserves_bound_local_arcs`: every concrete same-tile arc of `ci` at
    /// `candidate` exists in the strict graph; with `inter_tile`, bound arcs
    /// to other tiles pass the capped output reach too.
    fn preserves_bound_local_arcs(
        &mut self,
        arch: &Arch,
        ci: CellIdx,
        candidate: BelId,
        tile: i32,
        inter_tile: bool,
    ) -> bool {
        let ctx = &arch.ctx;
        for (&name, port) in ctx.cell(ci).ports.iter() {
            let Some(net) = port.net else { continue };
            let n = ctx.net(net);
            if port.dir == PortType::In
                && let Some(d) = n.driver
                && ctx.cell(d.cell).bel.is_some()
                && name != ids::CLK
                && ctx.cell(d.cell).ty == ids::GENERIC_SLICE
            {
                let dbel = ctx.cell(d.cell).bel;
                let other = ctx.bel_location(dbel);
                let src = ctx.dev.bel_pin_wire(dbel, d.port);
                let dst = ctx.dev.bel_pin_wire(candidate, name);
                if tkey(other.x, other.y) == tile {
                    if !self.wire_reaches(ctx, src, dst) {
                        return false;
                    }
                } else if inter_tile && !self.output_reach_ok(ctx, src, dst) {
                    return false;
                }
            }
            if port.dir == PortType::Out {
                for (_, user) in n.users.iter() {
                    let u = ctx.cell(user.cell);
                    if u.bel.is_none() || u.ty != ids::GENERIC_SLICE || user.port == ids::CLK {
                        continue;
                    }
                    let other = ctx.bel_location(u.bel);
                    let src = ctx.dev.bel_pin_wire(candidate, name);
                    let dst = ctx.dev.bel_pin_wire(u.bel, user.port);
                    if tkey(other.x, other.y) == tile {
                        if !self.wire_reaches(ctx, src, dst) {
                            return false;
                        }
                    } else if inter_tile && !self.output_reach_ok(ctx, src, dst) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// `pack_condplace` (`AGRV2K_CONDPLACE`): embed the post-pack slice graph on
/// the silicon-conducting tile graph (`ua.tile_adj` over `ua.slice_tiles`,
/// anchored at `ua.bram_approach`), then bind every cell on its tile.
pub fn pack_condplace(arch: &mut Arch) -> Result<()> {
    if !arch.ctx.env.is_set("AGRV2K_CONDPLACE") || arch.ua.tile_adj.is_empty() {
        return Ok(());
    }
    let mut cp = condplace_embed(arch)?;

    let allow_odd_fallback = cp.dense_mcu_odd || arch.ctx.env.is_set("AGRV2K_STRICT_ALLOW_ODD");
    let cells = cp.cells.clone();
    for &ci in &cells {
        let t = cp.assign.get(&ci).copied().unwrap_or(0);
        let mut b = BelId::NONE;
        // Source-typed odd admission uses the complete slot order; the
        // historical even-first order is kept when it is disabled.
        let passes = if cp.typed_odd_slots {
            1
        } else if allow_odd_fallback {
            2
        } else {
            1
        };
        let slot_step = if cp.typed_odd_slots { 1 } else { 2 };
        if cp.dense_mcu_odd {
            arch.ctx
                .cell_mut(ci)
                .attrs
                .insert(ids::AGRV2K_DENSE_MCU_ODD_OK, Property::from(1));
        }
        {
            let a: &Arch = arch;
            let ctx = &a.ctx;
            // First a slot whose output also reaches every bound consumer in
            // other tiles; then the historical same-tile check.
            let mut attempt = 0;
            while attempt < 2 && b.is_none() {
                let mut pass = 0;
                while pass < passes && b.is_none() {
                    let mut z = pass;
                    while z < 16 {
                        // X15Y12_SLICE4's combinational output (OMUX14) reaches
                        // only the right-hand routing component.
                        if (t >> 8) == 15 && (t & 0xff) == 12 && z == 4 && ff_used(ctx, ci) == 0 {
                            z += slot_step;
                            continue;
                        }
                        let try_b = bel_by_name_asserted(ctx, &slice_bel_name(t, z));
                        if try_b.is_some()
                            && a.check_bel_avail(try_b)
                            && slice_data_inputs_have_ingress(a, ci, try_b, false)
                            && cp.slots_fit(a, None, t, Some(ci), try_b)
                            && cp.preserves_bound_local_arcs(a, ci, try_b, t, attempt == 0)
                        {
                            b = try_b;
                            break;
                        }
                        z += slot_step;
                    }
                    pass += 1;
                }
                attempt += 1;
            }
        }
        if b.is_none() {
            bail!(
                "agrv2k: no compatible free slice bel on assigned tile ({},{}) for cell '{}' (check slot capacity and bound local-arc constraints)",
                t >> 8,
                t & 0xff,
                arch.ctx.cell_name(ci)
            );
        }
        arch.bind_bel(b, ci, Strength::Locked);
    }
    if cp.dense_mcu_odd && arch.ctx.env.is_set("AGRV2K_LOCK_DENSE_LOCAL_EARLY") {
        lock_dense_local_arcs(arch)?;
    }
    // Where the BRAM-adjacent cells landed decides whether the read lanes can
    // route out of the approach column; report them.
    {
        let ctx = &arch.ctx;
        let mut per_tile: BTreeMap<String, i32> = BTreeMap::new();
        for &ci in &cells {
            if cp.bramadj.contains(&ci) && ctx.cell(ci).bel.is_some() {
                let l = ctx.bel_location(ctx.cell(ci).bel);
                *per_tile.entry(format!("X{}Y{}", l.x, l.y)).or_insert(0) += 1;
            }
        }
        if !per_tile.is_empty() {
            let summary = per_tile
                .iter()
                .map(|(tile, n)| format!("{tile}:{n}"))
                .collect::<Vec<_>>()
                .join(" ");
            ctx.log.info(format!(
                "agrv2k: CONDPLACE BRAM-adjacent cells by tile: {summary}"
            ));
        }
    }
    arch.ctx.log.info(format!(
        "agrv2k: CONDPLACE embedded {} cells on conducting tiles (cap {}, {} exit-drivers)",
        cells.len(),
        cp.cap,
        cp.exitdrv.len()
    ));
    Ok(())
}

/// A same-tile arc of `AGRV2K_LOCK_DENSE_LOCAL_EARLY` (`DenseLocalArc`).
struct DenseLocalArc {
    net: NetIdx,
    user: CellIdx,
    port: crate::id::Id,
    tile: i32,
    flex: i32,
}

/// The `AGRV2K_LOCK_DENSE_LOCAL_EARLY` block of `pack_condplace`: pre-route
/// every bound same-tile slice arc over in-tile strict pips, least flexible
/// first.
fn lock_dense_local_arcs(arch: &mut Arch) -> Result<()> {
    let mut local_arcs: Vec<DenseLocalArc> = Vec::new();
    {
        let ctx = &arch.ctx;
        for net in ctx.net_list() {
            let n = ctx.net(net);
            let Some(driver) = n.driver else { continue };
            let dc = ctx.cell(driver.cell);
            if dc.ty != ids::GENERIC_SLICE || dc.bel.is_none() {
                continue;
            }
            let dl = ctx.bel_location(dc.bel);
            let tile = tkey(dl.x, dl.y);
            for (_, user) in n.users.iter() {
                let uc = ctx.cell(user.cell);
                if uc.ty != ids::GENERIC_SLICE || uc.bel.is_none() {
                    continue;
                }
                let ul = ctx.bel_location(uc.bel);
                if tkey(ul.x, ul.y) != tile {
                    continue;
                }
                let target = ctx.dev.bel_pin_wire(uc.bel, user.port);
                let mut uphill: HashSet<i32> = HashSet::from([target.index() as i32]);
                let mut q = vec![target];
                let mut head = 0;
                while head < q.len() {
                    for &pip in ctx.dev.pips_uphill(q[head]) {
                        let pl = ctx.pip_location(pip);
                        if tkey(pl.x, pl.y) != tile {
                            continue;
                        }
                        let src = ctx.dev.pip(pip).src;
                        if uphill.insert(src.index() as i32) {
                            q.push(src);
                        }
                    }
                    head += 1;
                }
                local_arcs.push(DenseLocalArc {
                    net,
                    user: user.cell,
                    port: user.port,
                    tile,
                    flex: uphill.len() as i32,
                });
            }
        }
        local_arcs.sort_by(|a, b| {
            if a.flex != b.flex {
                return a.flex.cmp(&b.flex);
            }
            if ctx.net(a.net).name != ctx.net(b.net).name {
                return ctx.net_name(a.net).cmp(ctx.net_name(b.net));
            }
            ctx.cell_name(a.user).cmp(ctx.cell_name(b.user))
        });
    }
    let (mut locked_arcs, mut locked_pips, mut deferred_arcs) = (0, 0, 0);
    for arc in &local_arcs {
        let route = {
            let a: &Arch = arch;
            let ctx = &a.ctx;
            let driver = ctx
                .net(arc.net)
                .driver
                .expect("local arc net lost its driver");
            let source = ctx.dev.bel_pin_wire(ctx.cell(driver.cell).bel, driver.port);
            let target = ctx.dev.bel_pin_wire(ctx.cell(arc.user).bel, arc.port);
            if ctx.bound_wire_net(target) == Some(arc.net) {
                locked_arcs += 1;
                continue;
            }
            let mut q = vec![source];
            let mut previous: HashMap<i32, PipId> = HashMap::new();
            previous.insert(source.index() as i32, PipId::NONE);
            let mut head = 0;
            while head < q.len() && !previous.contains_key(&(target.index() as i32)) {
                for &pip in ctx.dev.pips_downhill(q[head]) {
                    let pl = ctx.pip_location(pip);
                    if tkey(pl.x, pl.y) != arc.tile
                        || !a.check_pip_avail_for_net(pip, Some(arc.net))
                    {
                        continue;
                    }
                    let dst = ctx.dev.pip(pip).dst;
                    if let std::collections::hash_map::Entry::Vacant(e) =
                        previous.entry(dst.index() as i32)
                    {
                        e.insert(pip);
                        q.push(dst);
                    }
                }
                head += 1;
            }
            if !previous.contains_key(&(target.index() as i32)) {
                deferred_arcs += 1;
                continue;
            }
            let mut route = Vec::new();
            let mut cursor = target;
            while cursor != source {
                let pip = previous[&(cursor.index() as i32)];
                route.push(pip);
                cursor = ctx.dev.pip(pip).src;
            }
            route.reverse();
            (source, route)
        };
        let (source, route) = route;
        if arch.ctx.bound_wire_net(source).is_none() {
            arch.bind_wire(source, arc.net, Strength::Locked)?;
        }
        for pip in route {
            let dst = arch.ctx.dev.pip(pip).dst;
            if arch.ctx.bound_wire_net(dst) == Some(arc.net) {
                continue;
            }
            arch.bind_pip(pip, arc.net, Strength::Locked)?;
            locked_pips += 1;
        }
        locked_arcs += 1;
    }
    arch.ctx.log.info(format!(
        "agrv2k: pre-routed {locked_arcs} dense same-tile arc(s) over {locked_pips} strict pip(s); {deferred_arcs} deferred to router2"
    ));
    Ok(())
}

/// Everything of `pack_condplace` before binding: candidate tiles, the slice
/// graph and its anchors, then the regional partition or the exact embedder.
/// The returned state's `assign` maps every cell of its `cells` to a tile.
fn condplace_embed(arch: &Arch) -> Result<CondPlace> {
    let ctx = &arch.ctx;
    let tile_adj = &arch.ua.tile_adj;
    let slice_tiles = &arch.ua.slice_tiles;
    let bram_approach = arch.ua.bram_approach;
    let mut cp = CondPlace {
        bram_approach,
        compact_anchor: -1,
        ..Default::default()
    };
    // MCU-exit funnel tile: default (14,12); AGRV2K_EXIT_TILE="x,y" overrides.
    let (mut exx, mut exy) = (14, 12);
    if let Some(e) = ctx.env.get("AGRV2K_EXIT_TILE")
        && let Some(comma) = e.find(',')
    {
        exx = atoi(&e[..comma]);
        exy = atoi(&e[comma + 1..]);
    }
    cp.exit = tkey(exx, exy);
    for (&src, sinks) in tile_adj {
        for &sink in sinks {
            cp.tile_pred.entry(sink).or_default().insert(src);
        }
    }
    // Candidate tiles: in the conducting graph and carrying a GENERIC_SLICE bel.
    let mut tileset = BTreeSet::new();
    for (&t, sinks) in tile_adj {
        if slice_tiles.contains(&t) {
            tileset.insert(t);
        }
        for &s in sinks {
            if slice_tiles.contains(&s) {
                tileset.insert(s);
            }
        }
    }
    cp.cand = tileset.into_iter().collect(); // sorted, SLICE-bearing only
    // AGRV2K_CONDPLACE_SEED perturbs the spill-tile order deterministically.
    let mut cond_seed: u32 = 0;
    if let Some(e) = ctx.env.get("AGRV2K_CONDPLACE_SEED") {
        cond_seed = strtol(e).0 as u32;
        let mut s = cond_seed;
        if s != 0 {
            let mut i = cp.cand.len();
            while i > 1 {
                s = s.wrapping_mul(1103515245).wrapping_add(12345);
                cp.cand.swap(i - 1, ((s >> 16) as usize) % i);
                i -= 1;
            }
        }
    }

    let mut cells: Vec<CellIdx> = Vec::new();
    for ci in ctx.cell_list() {
        let c = ctx.cell(ci);
        if c.ty != ids::GENERIC_SLICE
            || c.bel.is_some()
            || c.cluster.is_some()
            || c.attrs.contains_key(&ids::BEL)
        {
            continue;
        }
        let endpoint = native_endpoint_requirement(ctx, Some(ci));
        if endpoint.malformed() {
            bail!(
                "agrv2k: CONDPLACE rejects malformed native endpoint on '{}': {}",
                ctx.cell_name(ci),
                endpoint.error
            );
        }
        if endpoint.active() {
            continue; // this family is deliberately owned by the ordinary placer
        }
        let mcu_endpoint = mcu_endpoint_requirement(ctx, Some(ci));
        if mcu_endpoint.malformed() {
            bail!(
                "agrv2k: CONDPLACE rejects malformed typed MCU endpoint on '{}': {}",
                ctx.cell_name(ci),
                mcu_endpoint.error
            );
        }
        if mcu_endpoint.active {
            continue; // typed HWDATA25 consumer is deliberately native-placed
        }
        if native_direct_d_pool_cell(ctx, Some(ci)) {
            continue; // this family is deliberately owned by the ordinary placer
        }
        let nm = ctx.cell_name(ci);
        if nm.contains("PACKER") || nm.contains("CARRY_VCC") {
            continue;
        }
        cells.push(ci);
    }
    let cellset: BTreeSet<CellIdx> = cells.iter().copied().collect();
    let mut exitpref: HashMap<CellIdx, i32> = HashMap::new();
    for &ci in &cells {
        // Walk both the registered-Q and combinational-F nets (and COUT).
        let mut outputs = BTreeSet::new();
        for pn in [ids::Q, ids::F, ids::COUT] {
            let Some(o) = ctx.get_port(ci, pn) else {
                continue;
            };
            if !outputs.insert(o) {
                continue;
            }
            for (_, u) in ctx.net(o).users.iter() {
                if pn != ids::COUT && ctx.cell(u.cell).ty == ids::MCU_DOUT {
                    cp.exitdrv.insert(ci);
                    let mut k = -1;
                    let kind = mcu_dout_lane(ctx.cell_name(u.cell), &mut k);
                    if kind != McuDoutLane::None && (0..=31).contains(&k) {
                        exitpref.insert(ci, tkey(14, mcu_dout_exit_row(kind, k)));
                    }
                }
                if cellset.contains(&u.cell) && u.cell != ci {
                    cp.deps.entry(ci).or_default().insert(u.cell);
                    cp.indeps.entry(u.cell).or_default().insert(ci);
                }
            }
        }
    }
    // BRAM-aware anchoring: slices touching the BRAM's nets must sit on a
    // tile conducting to the BRAM's approach column.
    if bram_approach >= 0 {
        let mut bram_nets = BTreeSet::new();
        for c in ctx.cell_list() {
            if ctx.cell(c).ty != ids::ALTA_BRAM9K {
                continue;
            }
            for (_, p) in ctx.cell(c).ports.iter() {
                if let Some(n) = p.net {
                    bram_nets.insert(ctx.net(n).name);
                }
            }
        }
        if !bram_nets.is_empty() {
            for &ci in &cells {
                for (_, p) in ctx.cell(ci).ports.iter() {
                    if let Some(n) = p.net
                        && bram_nets.contains(&ctx.net(n).name)
                    {
                        cp.bramadj.insert(ci);
                        break;
                    }
                }
            }
        }
    }
    // Physical-I/O and MCU-bus anchors: record the nearest slice tile for
    // direct endpoint consumers/drivers.
    let mut iopref = exitpref.clone();
    let mut io_roots: Vec<i32> = Vec::new();
    let exit_roots: BTreeSet<i32> = exitpref.values().copied().collect();
    io_roots.extend(exit_roots.iter().rev().copied());
    for io in ctx.cell_list() {
        let ioc = ctx.cell(io);
        if ioc.ty != ids::GENERIC_IOB || ioc.bel.is_none() {
            continue;
        }
        let iloc = ctx.bel_location(ioc.bel);
        let (mut near, mut bestd) = (-1, 1_000_000);
        for &t in slice_tiles {
            let d = ((t >> 8) - iloc.x).abs() + ((t & 0xff) - iloc.y).abs();
            if d < bestd {
                bestd = d;
                near = t;
            }
        }
        if near < 0 {
            continue;
        }
        let from_pad = ctx.get_port(io, ids::O);
        let mut is_clock_iob = false;
        if let Some(fp) = from_pad {
            for (_, u) in ctx.net(fp).users.iter() {
                if u.port == ids::CLK || u.port == ids::CLK0 || u.port == ids::CLK1 {
                    is_clock_iob = true;
                }
            }
        }
        let mut input_has_fabric_user = false;
        if let Some(fp) = from_pad
            && !is_clock_iob
        {
            for (_, u) in ctx.net(fp).users.iter() {
                let uc = ctx.cell(u.cell);
                if uc.ty == ids::GENERIC_SLICE && uc.bel.is_some() {
                    let l = ctx.bel_location(uc.bel);
                    io_roots.push(tkey(l.x, l.y));
                }
                if cellset.contains(&u.cell) {
                    iopref.insert(u.cell, near);
                    input_has_fabric_user = true;
                }
            }
        }
        if input_has_fabric_user {
            io_roots.push(near);
        }
        if let Some(to_pad) = ctx.get_port(io, ids::I)
            && let Some(d) = ctx.net(to_pad).driver
        {
            let dc = ctx.cell(d.cell);
            if dc.ty == ids::GENERIC_SLICE && dc.bel.is_some() {
                let l = ctx.bel_location(dc.bel);
                io_roots.push(tkey(l.x, l.y));
            }
            if cellset.contains(&d.cell) {
                iopref.insert(d.cell, near);
            }
        }
    }
    // Pin-packed slices are absent from `cells`; keep their immediate
    // consumers and unplaced input drivers near the physical endpoint.
    for anchor in ctx.cell_list() {
        let ac = ctx.cell(anchor);
        if ac.ty != ids::GENERIC_SLICE || ac.bel.is_none() {
            continue;
        }
        let l = ctx.bel_location(ac.bel);
        let tile = tkey(l.x, l.y);
        let Some(out) = ctx
            .get_port(anchor, ids::Q)
            .or_else(|| ctx.get_port(anchor, ids::F))
        else {
            continue;
        };
        let mut feeds_unplaced = false;
        for (_, u) in ctx.net(out).users.iter() {
            if cellset.contains(&u.cell) {
                iopref.insert(u.cell, tile);
                feeds_unplaced = true;
            }
        }
        let mut fed_by_unplaced = false;
        for (_, p) in ac.ports.iter() {
            if p.dir == PortType::In
                && let Some(n) = p.net
                && let Some(d) = ctx.net(n).driver
                && cellset.contains(&d.cell)
            {
                iopref.insert(d.cell, tile);
                fed_by_unplaced = true;
            }
        }
        if feeds_unplaced {
            io_roots.push(tile);
        }
        if fed_by_unplaced {
            io_roots.push(tile);
        }
    }
    // Carry the allocator's MCU source-row decision into the placement
    // problem: multi-source BFS over the forward slice graph gives the bounded
    // downstream cone a preferred row and a depth.
    let mut mcu_row_depth: HashMap<CellIdx, BTreeMap<i32, i32>> = HashMap::new();
    let mut mcu_anchor_rows: BTreeMap<i32, i32> = BTreeMap::new();
    let mut mcu_queue: VecDeque<(CellIdx, i32, i32)> = VecDeque::new();
    let mut mcu_cone_limit = 8;
    if let Some(e) = ctx.env.get("AGRV2K_MCU_CONE_DEPTH") {
        mcu_cone_limit = 1.max(atoi(e));
    }
    for anchor in ctx.cell_list() {
        let ac = ctx.cell(anchor);
        if ac.ty != ids::GENERIC_SLICE || ac.bel.is_none() {
            continue;
        }
        let Some(row_attr) = ac.attrs.get(&ids::AGRV2K_MCU_ENTRY_ROW) else {
            continue;
        };
        let row = row_attr.as_int64() as i32;
        *mcu_anchor_rows.entry(row).or_insert(0) += 1;
        let mut outputs = BTreeSet::new();
        for pn in [ids::Q, ids::F] {
            let Some(out) = ctx.get_port(anchor, pn) else {
                continue;
            };
            if !outputs.insert(out) {
                continue;
            }
            for (_, u) in ctx.net(out).users.iter() {
                if cellset.contains(&u.cell) {
                    mcu_queue.push_back((u.cell, row, 1));
                }
            }
        }
    }
    while let Some((cell, row, depth)) = mcu_queue.pop_front() {
        if depth > mcu_cone_limit {
            continue;
        }
        let by_row = mcu_row_depth.entry(cell).or_default();
        if by_row.get(&row).is_some_and(|&old| old <= depth) {
            continue;
        }
        by_row.insert(row, depth);
        for &next in cp.deps(cell) {
            mcu_queue.push_back((next, row, depth + 1));
        }
    }
    for (&cell, rows) in &mcu_row_depth {
        let best_depth = rows.values().copied().fold(1_000_000, i32::min);
        let (mut row_sum, mut row_count) = (0, 0);
        for (&row, &depth) in rows {
            if depth == best_depth {
                row_sum += row;
                row_count += 1;
            }
        }
        cp.mcu_pref.insert(
            cell,
            McuConePref {
                row: (row_sum + row_count / 2) / row_count,
                depth: best_depth,
            },
        );
    }
    // Each direct MCU-fed producer and its immediate fanout become one
    // bounded packing unit; ownership of shared consumers is deterministic.
    let mut mcu_roots: Vec<CellIdx> = cp
        .mcu_pref
        .iter()
        .filter(|(_, p)| p.depth == 1)
        .map(|(&c, _)| c)
        .collect();
    mcu_roots.sort_by(|&a, &b| {
        let (af, bf) = (cp.deps(a).len(), cp.deps(b).len());
        bf.cmp(&af).then_with(|| name_cmp(ctx, a, b))
    });
    let has_carry_port = |m: CellIdx| {
        let ports = &ctx.cell(m).ports;
        ports.contains_key(&ids::CIN) || ports.contains_key(&ids::COUT)
    };
    let mut mcu_groups: Vec<McuPackingGroup> = Vec::new();
    let mut mcu_group_for_cell: HashMap<CellIdx, usize> = HashMap::new();
    let mut mcu_carry_atomic_members: BTreeSet<CellIdx> = BTreeSet::new();
    for &root_ci in &mcu_roots {
        if mcu_group_for_cell.contains_key(&root_ci) {
            continue;
        }
        let mut group = McuPackingGroup {
            members: vec![root_ci],
            carry_atomic: false,
            atomic_count: 1,
        };
        let mut immediate: Vec<CellIdx> = cp.deps(root_ci).iter().copied().collect();
        immediate.sort_by(|&a, &b| name_cmp(ctx, a, b));
        for consumer in immediate {
            if !mcu_group_for_cell.contains_key(&consumer) {
                group.members.push(consumer);
            }
        }
        if group.members.iter().any(|&m| has_carry_port(m)) {
            group.carry_atomic = true;
        }
        // Keep the root and its first three owned consumers atomic, hard
        // carry consumers first, then stable names.
        mcu_carry_atomic_members.insert(root_ci);
        let mut atomic_consumers: Vec<CellIdx> = group.members[1..].to_vec();
        atomic_consumers.sort_by(|&a, &b| {
            has_carry_port(b)
                .cmp(&has_carry_port(a))
                .then_with(|| name_cmp(ctx, a, b))
        });
        for &m in atomic_consumers.iter().take(3) {
            mcu_carry_atomic_members.insert(m);
        }
        group.atomic_count = 1 + atomic_consumers.len().min(3) as i32;
        let gid = mcu_groups.len();
        for &member in &group.members {
            mcu_group_for_cell.insert(member, gid);
        }
        mcu_groups.push(group);
    }
    let mut mcu_region_root = -1;
    for (&row, &count) in &mcu_anchor_rows {
        if mcu_region_root < 0 || count > mcu_anchor_rows[&mcu_region_root] {
            mcu_region_root = row;
        }
    }
    if !cp.mcu_pref.is_empty() {
        ctx.log.info(format!(
            "agrv2k: MCU consumer-first placement carries {} source row(s) into {} downstream cell(s), depth <= {mcu_cone_limit}",
            mcu_anchor_rows.len(),
            cp.mcu_pref.len()
        ));
    }
    for mcu in ctx.cell_list() {
        let mc = ctx.cell(mcu);
        if mc.ty != ids::MCU_DIN || mc.bel.is_none() {
            continue;
        }
        let name = ctx.cell_name(mcu);
        let mut near = -1;
        let hwbit = parse_after(name, "hwdata");
        let habit = parse_after(name, "haddr");
        if (0..=31).contains(&hwbit) {
            near = tkey(14, if hwbit <= 17 { 10 } else { 9 });
        } else if (0..=31).contains(&habit) {
            near = tkey(
                14,
                if habit <= 9 {
                    12
                } else if habit <= 29 {
                    11
                } else {
                    10
                },
            );
        } else if name.contains("hwrite")
            || name.contains("hready")
            || name.contains("htrans")
            || name.contains("hsize")
            || name.contains("hburst")
        {
            near = tkey(14, 12);
        }
        if near >= 0
            && let Some(from_mcu) = ctx.get_port(mcu, ids::DIN)
        {
            for (_, u) in ctx.net(from_mcu).users.iter() {
                if cellset.contains(&u.cell) {
                    iopref.insert(u.cell, near);
                }
            }
        }
    }
    cp.iopref = iopref;
    // CONNECTIVITY (BFS) ORDER from the anchors, so connected cells co-locate.
    {
        let mut order: Vec<CellIdx> = Vec::with_capacity(cells.len());
        let mut seen: BTreeSet<CellIdx> = BTreeSet::new();
        let mut q: Vec<CellIdx> = Vec::new();
        let mut head = 0;
        let push = |c: CellIdx, seen: &mut BTreeSet<CellIdx>, q: &mut Vec<CellIdx>| {
            if seen.insert(c) {
                q.push(c);
            }
        };
        // Each MCU-fed producer with its immediate consumers first.
        for group in &mcu_groups {
            for &member in &group.members {
                if seen.insert(member) {
                    order.push(member);
                }
            }
        }
        if !mcu_groups.is_empty() {
            ctx.log.info(format!(
                "agrv2k: ordered {} immediate MCU-fed packing group(s), {} carry-atomic",
                mcu_groups.len(),
                mcu_groups.iter().filter(|g| g.carry_atomic).count()
            ));
        }
        for &ci in &cells {
            // seed anchored cells first (exit-drivers, BRAM-adjacent), in current order
            if cp.exitdrv.contains(&ci) || cp.bramadj.contains(&ci) {
                push(ci, &mut seen, &mut q);
            }
        }
        let reverse = ctx.env.is_set("AGRV2K_BFS_REVERSE");
        loop {
            if head < q.len() {
                let ci = q[head];
                head += 1;
                order.push(ci);
                // Stable cell names, not set order, decide the neighbour order.
                let mut neighbours: Vec<CellIdx> = cp.deps(ci).iter().copied().collect();
                neighbours.extend(cp.indeps(ci).iter().copied());
                neighbours.sort_by(|&a, &b| {
                    if reverse {
                        name_cmp(ctx, b, a)
                    } else {
                        name_cmp(ctx, a, b)
                    }
                });
                for nb in neighbours {
                    push(nb, &mut seen, &mut q);
                }
            } else {
                // queue drained -> seed the highest-degree unplaced cell as a new component root
                let mut best = None;
                let mut bd = 0;
                for &ci in &cells {
                    if !seen.contains(&ci) {
                        let d = cp.deps(ci).len() + cp.indeps(ci).len();
                        if best.is_none() || d > bd {
                            best = Some(ci);
                            bd = d;
                        }
                    }
                }
                let Some(best) = best else { break };
                push(best, &mut seen, &mut q);
            }
        }
        cells = order;
    }
    cp.typed_odd_slots = ctx.source_typed_xbar_enabled();
    cp.cap = 1;
    if let Some(e) = ctx.env.get("AGRV2K_CONDPLACE_CAP") {
        cp.cap = 1.max(atoi(e));
    }
    // Promote only the cap-8 wide-MCU rung to the complete 16-site tile.
    cp.dense_mcu_odd = !mcu_groups.is_empty() && cells.len() > 16 && cp.cap >= 8;
    if cp.dense_mcu_odd {
        cp.cap = 16;
        ctx.log
            .info("agrv2k: wide-MCU density rung enables all 16 modeled slice sites per tile");
    }
    let cap = cp.cap;

    // COMPACTNESS (AGRV2K_COMPACT_MAXD): a hard Manhattan radius.
    if let Some(e) = ctx.env.get("AGRV2K_COMPACT_MAXD") {
        cp.compact_maxd = 0.max(atoi(e));
    }

    // occ_comb: X15Y12_SLICE4 takes only registered cells.
    for c in ctx.cell_list() {
        let ci = ctx.cell(c);
        if ci.ty == ids::GENERIC_SLICE && ci.bel.is_some() {
            let l = ctx.bel_location(ci.bel);
            let t = tkey(l.x, l.y);
            *cp.occ.entry(t).or_insert(0) += 1;
            if ff_used(ctx, c) == 0 {
                *cp.occ_comb.entry(t).or_insert(0) += 1;
            }
        }
    }
    cp.cells = cells;
    let ncells = cp.cells.len();

    // MEDIUM/LARGE-DESIGN REGIONAL placement: a compact capacity-complete
    // region, greedily partitioned; small designs keep the exact embedder.
    let mut large_placed = false;
    let force_exact = ctx.env.is_set("AGRV2K_CONDPLACE_EXACT");
    let use_regional = !force_exact && (ncells > 16 || ctx.env.is_set("AGRV2K_CONDPLACE_REGIONAL"));
    if use_regional {
        let mut root = bram_approach;
        if cp.bramadj.is_empty() && mcu_region_root >= 0 {
            root = tkey(14, mcu_region_root);
        } else if cp.bramadj.is_empty() && !io_roots.is_empty() {
            root = io_roots[0];
        }
        if !slice_tiles.contains(&root) {
            root = cp.cand.first().copied().unwrap_or(-1);
            // Prefer a slice tile immediately connected to the hard-block approach.
            if let Some(n) = sorted_successors(tile_adj, bram_approach)
                .into_iter()
                .find(|n| slice_tiles.contains(n))
            {
                root = n;
            }
        }

        let mut region: Vec<i32> = cp.cand.clone();
        // Physical distance order; the seed perturbs equal-radius tiles.
        let (rx, ry) = (root >> 8, root & 0xff);
        region.sort_by(|&a, &b| {
            let da = ((a >> 8) - rx).abs() + ((a & 0xff) - ry).abs();
            let db = ((b >> 8) - rx).abs() + ((b & 0xff) - ry).abs();
            if da != db {
                return da.cmp(&db);
            }
            if cond_seed != 0 {
                let ha = ((a as u32) ^ cond_seed).wrapping_mul(2654435761);
                let hb = ((b as u32) ^ cond_seed).wrapping_mul(2654435761);
                if ha != hb {
                    return ha.cmp(&hb);
                }
            }
            a.cmp(&b)
        });
        // The opt-in Manhattan bound, applied to the regional candidates.
        if cp.compact_maxd > 0 {
            let maxd = cp.compact_maxd;
            region.retain(|&t| ((t >> 8) - rx).abs() + ((t & 0xff) - ry).abs() <= maxd);
            ctx.log.info(format!(
                "agrv2k: REGIONAL compact radius {maxd} exposes {}/{} candidate tiles around {rx},{ry}",
                region.len(),
                cp.cand.len()
            ));
            if region.is_empty() {
                bail!(
                    "agrv2k: REGIONAL compact radius {maxd} leaves no slice tile around root {rx},{ry}"
                );
            }
        }
        let preplaced_slices: usize = cp.occ.values().map(|&v| v as usize).sum();
        let mut need_tiles = (ncells + preplaced_slices).div_ceil(cap as usize);
        if cp.dense_mcu_odd {
            // Expose 20% deterministic routing slack at full 16-site density.
            let route_slack = 2.max(need_tiles.div_ceil(5));
            need_tiles += route_slack;
            ctx.log.info(format!(
                "agrv2k: wide-MCU density exposes {route_slack} routing-slack tile(s)"
            ));
        }
        if let Some(e) = ctx.env.get("AGRV2K_CONDPLACE_SLACK_TILES") {
            need_tiles += 0.max(atoi(e)) as usize;
        }
        // Reserve enough nearest tiles around every I/O anchor for its direct root cells.
        let mut pref_count: HashMap<i32, i32> = HashMap::new();
        for &p in cp.iopref.values() {
            *pref_count.entry(p).or_insert(0) += 1;
        }
        let mut forced: BTreeSet<i32> = BTreeSet::new();
        for (&anchor, &count) in &pref_count {
            // Under compactness the forced capacity comes from the bounded region.
            let mut byio = if cp.compact_maxd > 0 {
                region.clone()
            } else {
                cp.cand.clone()
            };
            byio.sort_by(|&a, &b| {
                tile_dist(a, anchor)
                    .cmp(&tile_dist(b, anchor))
                    .then(a.cmp(&b))
            });
            let n = (count + cap - 1) / cap;
            for &t in byio.iter().take(n.max(0) as usize) {
                forced.insert(t);
            }
        }
        if region.len() > need_tiles {
            let mut chosen: Vec<i32> = region[..need_tiles].to_vec();
            let mut have: BTreeSet<i32> = chosen.iter().copied().collect();
            for &t in &forced {
                if have.contains(&t) {
                    continue;
                }
                let mut pos = chosen.len();
                while pos > 0 && forced.contains(&chosen[pos - 1]) {
                    pos -= 1;
                }
                if pos == 0 {
                    break;
                }
                have.remove(&chosen[pos - 1]);
                chosen[pos - 1] = t;
                have.insert(t);
            }
            region = chosen;
        }

        let region_preplaced: i32 = region.iter().filter_map(|t| cp.occ.get(t)).sum();
        ctx.log.info(format!(
            "agrv2k: REGIONAL capacity: {ncells} cells, {preplaced_slices} preplaced total/{region_preplaced} in region, {}/{} tiles exposed at cap {cap}",
            region.len(),
            cp.cand.len()
        ));

        let rank: HashMap<i32, i32> = region
            .iter()
            .enumerate()
            .map(|(i, &t)| (t, i as i32))
            .collect();
        let mut mcu_group_primary: HashMap<usize, i32> = HashMap::new();
        let mut mcu_group_spill: HashMap<usize, i32> = HashMap::new();
        large_placed = true;
        let cells = cp.cells.clone();
        for &ci in &cells {
            let mut best = -1;
            let mut best_score = -1_000_000_000;
            let comb = CondPlace::is_combinational(ctx, ci);
            'tiles: for &t in &region {
                let used = cp.occ.get(&t).copied().unwrap_or(0);
                if used >= cap {
                    continue;
                }
                if !cp.slots_fit(arch, Some(ci), t, None, BelId::NONE) {
                    continue;
                }
                // The wire-level rule of `feasible`, so a driver of a pin-packed
                // consumer is not seated where no slot can reach it.
                if !cp.tile_has_reaching_slot(arch, ci, t) {
                    continue;
                }
                if comb {
                    let comb_used = cp.occ_comb.get(&t).copied().unwrap_or(0);
                    if comb_used >= cp.available_slot_cap(ctx, t, ci) {
                        continue;
                    }
                }
                let mut score = -rank[&t];
                if cp.bramadj.contains(&ci) {
                    if t == root {
                        score += 5000;
                    } else if conduct(tile_adj, t, root) {
                        score += 1500;
                    }
                }
                if let Some(&p) = cp.iopref.get(&ci) {
                    let md = tile_dist(t, p);
                    score += if t == p { 50000 } else { 5000 - 500 * md };
                }
                if let Some(mp) = cp.mcu_pref.get(&ci) {
                    let px = 20.min(14 + (mp.depth + 1) / 2);
                    let py = mp.row;
                    let md = ((t >> 8) - px).abs() + 2 * ((t & 0xff) - py).abs();
                    score += 8000 - 500 * md;
                    if (t >> 8) < 14 {
                        score -= 8000;
                    }
                }
                if let Some(&gid) = mcu_group_for_cell.get(&ci) {
                    let size = mcu_groups[gid].members.len() as i32;
                    if size > 2 * cap {
                        continue;
                    }
                    match mcu_group_primary.get(&gid).copied() {
                        None => {
                            // A group's first cell selects its primary tile: room for
                            // the atomic prefix, and one neighbour for the rest.
                            let free_primary = cap - used;
                            if free_primary < mcu_groups[gid].atomic_count {
                                continue;
                            }
                            let remaining = size - free_primary;
                            if remaining > 0 {
                                let mut adjacent_capacity = false;
                                for &n in &region {
                                    let md = tile_dist(n, t);
                                    let nused = cp.occ.get(&n).copied().unwrap_or(0);
                                    if md == 1 && cap - nused >= remaining {
                                        adjacent_capacity = true;
                                        break;
                                    }
                                }
                                if !adjacent_capacity {
                                    continue 'tiles;
                                }
                            }
                            score += 2000 * free_primary;
                        }
                        Some(primary) => {
                            let same = t == primary;
                            let md = tile_dist(t, primary);
                            let spill = mcu_group_spill.get(&gid).copied();
                            let fits_two = size <= 2 * cap;
                            if mcu_carry_atomic_members.contains(&ci) && !same {
                                continue;
                            }
                            if fits_two && !same {
                                if let Some(s) = spill {
                                    if t != s {
                                        continue;
                                    }
                                } else if md != 1 {
                                    continue;
                                }
                            }
                            if same {
                                score += 120000;
                            } else if spill == Some(t) {
                                score += 100000;
                            } else if md == 1 {
                                score += 90000;
                            }
                        }
                    }
                }
                let mut assigned_nb = 0;
                for nb in cp.deps(ci) {
                    if let Some(&a) = cp.assign.get(nb) {
                        assigned_nb += 1;
                        score += if a == t {
                            10000
                        } else if conduct(tile_adj, t, a) {
                            1000
                        } else {
                            0
                        };
                    }
                }
                for nb in cp.indeps(ci) {
                    if let Some(&a) = cp.assign.get(nb) {
                        assigned_nb += 1;
                        score += if a == t {
                            10000
                        } else if conduct(tile_adj, a, t) {
                            1000
                        } else {
                            0
                        };
                    }
                }
                // Fill a used tile before opening a remote one for a new component.
                if assigned_nb == 0 && used > 0 {
                    score += 50;
                }
                if score > best_score {
                    best_score = score;
                    best = t;
                }
            }
            if best < 0 {
                if let Some(&gid) = mcu_group_for_cell.get(&ci) {
                    ctx.log.info(format!(
                        "agrv2k: density group {gid} failed at cell '{}' (size {}, atomic {}, primary {}, spill {})",
                        ctx.cell_name(ci),
                        mcu_groups[gid].members.len(),
                        mcu_groups[gid].atomic_count,
                        if mcu_group_primary.contains_key(&gid) { "set" } else { "unset" },
                        if mcu_group_spill.contains_key(&gid) { "set" } else { "unset" }
                    ));
                }
                large_placed = false;
                break;
            }
            cp.assign.insert(ci, best);
            *cp.occ.entry(best).or_insert(0) += 1;
            if comb {
                *cp.occ_comb.entry(best).or_insert(0) += 1;
            }
            if let Some(&gid) = mcu_group_for_cell.get(&ci) {
                match mcu_group_primary.get(&gid).copied() {
                    None => {
                        mcu_group_primary.insert(gid, best);
                    }
                    Some(primary) => {
                        if best != primary && !mcu_group_spill.contains_key(&gid) {
                            mcu_group_spill.insert(gid, best);
                        }
                    }
                }
            }
        }
        if large_placed {
            ctx.log.info(format!(
                "agrv2k: REGIONAL-placed {ncells} cells across {}/{} candidate tiles (cap {cap}, root {},{})",
                cp.occ.len(),
                region.len(),
                root >> 8,
                root & 0xff
            ));
        }
        if large_placed && !mcu_groups.is_empty() {
            ctx.log.info(format!(
                "agrv2k: density-packed {} MCU groups into {} primary/{} adjacent spill tiles",
                mcu_groups.len(),
                mcu_group_primary.len(),
                mcu_group_spill.len()
            ));
        }
    }

    // A wide MCU design must not fall through to the exact embedder after a
    // density constraint fails: the CLI retries the next capacity rung.
    if use_regional && !large_placed && !mcu_groups.is_empty() {
        bail!(
            "agrv2k: MCU density packing could not fit {} immediate group(s) at cap {cap}; retry a higher bounded capacity rung",
            mcu_groups.len()
        );
    }

    // BOUNDED-BACKTRACKING placement with a node budget.
    cp.budget = 4_000_000;
    if let Some(e) = ctx.env.get("AGRV2K_CONDPLACE_BUDGET") {
        cp.budget = strtol(e).0;
    }
    if !large_placed && !cp.place(arch, 0) {
        bail!(
            "agrv2k: CONDPLACE could not embed {ncells} cells within the search budget (raise AGRV2K_CONDPLACE_CAP / AGRV2K_CONDPLACE_BUDGET, or the design exceeds the conducting graph's capacity)"
        );
    }
    Ok(cp)
}
