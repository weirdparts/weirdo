use super::*;

impl Arch {
    /// `is_lut_swap_pip` (line 18380).
    pub fn is_lut_swap_pip(&self, pip: PipId) -> bool {
        let index = i64::from(pip.0);
        let first = i64::from(self.ua.lut_swap_first_pip);
        self.ua.lut_swap_active
            && index >= first
            && ((index - first) as usize) < self.ua.lut_swap_pip_allowed.len()
    }

    /// `lut_swap_pip_ok` (line 18386).
    pub fn lut_swap_pip_ok(&self, pip: PipId) -> bool {
        self.ua.lut_swap_pip_allowed
            [(i64::from(pip.0) - i64::from(self.ua.lut_swap_first_pip)) as usize]
            != 0
    }

    /// `setup_lut_pin_swap` (line 18393): called last in preRoute(), after
    /// every typed pre-route reservation. Adds the pseudo `LUTPERM` sinks and
    /// pips (placement never saw them) and maps each swappable LUT input to
    /// its pseudo pin.
    pub fn setup_lut_pin_swap(&mut self) -> Result<()> {
        self.ua.lut_swap_cells.clear();
        self.ua.lut_swap_pip_allowed.clear();
        self.ua.lut_swap_first_pip = -1;
        self.ua.lut_swap_active = false;
        if !lut_pin_swap_enabled(&self.ctx)? {
            return Ok(());
        }
        let mut derange: BTreeSet<String> = BTreeSet::new();
        if let Some(spec) = self.ctx.env.get("AGRV2K_LUT_PIN_SWAP_TEST_DERANGE") {
            // Test hook: forbid the identity pseudo pip on the named cells
            // ("*" = all). The CLI never sets it.
            for token in spec.split(',') {
                if !token.is_empty() {
                    derange.insert(token.to_string());
                }
            }
        }
        let mut frozen_cells: BTreeMap<String, i32> = BTreeMap::new();
        let mut frozen_pins: BTreeMap<String, i32> = BTreeMap::new();
        let mut cells: Vec<CellIdx> = self
            .ctx
            .cell_list()
            .into_iter()
            .filter(|&c| self.ctx.cell(c).ty == ids::GENERIC_SLICE)
            .collect();
        cells.sort_by(|&a, &b| self.ctx.cell_name(a).cmp(self.ctx.cell_name(b)));
        let mut swap_cells: Vec<LutSwapCell> = Vec::new();
        for cell in cells {
            let cell_reason = lut_swap_cell_freeze_reason(&self.ctx, cell);
            if !cell_reason.is_empty() {
                if self.ctx.debug {
                    self.ctx.log.info(format!(
                        "agrv2k: LUT pin swap: '{}' frozen: {cell_reason}",
                        self.ctx.cell_name(cell)
                    ));
                }
                *frozen_cells.entry(cell_reason).or_insert(0) += 1;
                continue;
            }
            let mut item = LutSwapCell {
                cell: Some(cell),
                ..Default::default()
            };
            let bel = self.ctx.cell(cell).bel;
            for k in 0..4 {
                item.imux[k] = self.ctx.bel_pin_wire_checked(bel, LUT_INPUTS[k])?;
            }
            for k in 0..4 {
                if item.imux[k].is_none() {
                    continue;
                }
                let net = self.ctx.get_port(cell, LUT_INPUTS[k]);
                let imux_free = self.ctx.bound_wire_net(item.imux[k]).is_none()
                    && !self.ua.carry_d_default_high_wires.contains(&item.imux[k]);
                if net.is_none() {
                    if imux_free {
                        item.pool_mask |= 1 << k;
                    }
                    continue;
                }
                let mut pin_reason = lut_swap_pin_freeze_reason(&self.ctx, cell, k);
                if pin_reason.is_empty() && !imux_free {
                    pin_reason = "pre-routed sink".to_string();
                }
                if !pin_reason.is_empty() {
                    *frozen_pins.entry(pin_reason).or_insert(0) += 1;
                    continue;
                }
                item.logical_mask |= 1 << k;
                item.pool_mask |= 1 << k;
            }
            if item.logical_mask == 0 || item.pool_mask.count_ones() < 2 {
                *frozen_cells
                    .entry("no alternative physical input".to_string())
                    .or_insert(0) += 1;
                continue;
            }
            swap_cells.push(item);
        }

        // Add the pseudo graph only now: placement never saw it.
        self.ua.lut_swap_first_pip = self.ctx.dev.pips.len() as i32;
        let derange_all = derange.contains("*");
        let bias_ns = lut_pin_swap_bias_ns(&self.ctx)?;
        for item in &mut swap_cells {
            let cell = item.cell.expect("swap cell");
            let bel = self.ctx.cell(cell).bel;
            let loc = self.ctx.bel_location(bel);
            let deranged = derange_all || derange.contains(self.ctx.cell_name(cell));
            for l in 0..4 {
                if item.logical_mask & (1 << l) == 0 {
                    continue;
                }
                let index = loc.z * 4 + l as i32;
                let wire_name = format!(
                    "X{}Y{}_LUTPERM{}{}",
                    loc.x,
                    loc.y,
                    if index < 10 { "0" } else { "" },
                    index
                );
                let wire_id = self.ctx.id(&wire_name);
                let wire = self.ctx.dev.add_wire(wire_id, ids::LUTPERM, loc.x, loc.y);
                self.ctx.resize_bindings();
                let timing = &mut self.ua.timing_node_by_wire;
                if timing.len() <= wire.index() {
                    timing.resize(wire.index() + 1, -1);
                }
                // Every IMUX of a tile shares one lookahead node, so the
                // zero-delay pseudo sink keeps an exact lower bound.
                if item.imux[l].index() < timing.len() {
                    timing[wire.index()] = timing[item.imux[l].index()];
                }
                item.pseudo[l] = wire;
                item.pseudo_pin[l] = self.ctx.id(&format!("LUTPERM_I[{l}]"));
                self.ctx
                    .dev
                    .add_bel_pin(bel, item.pseudo_pin[l], wire, PortType::In);
                for j in 0..4 {
                    if item.pool_mask & (1 << j) == 0 {
                        continue;
                    }
                    let pip_name = format!("{}.{}", self.ctx.wire_name(item.imux[j]), wire_name);
                    let delay = self.ctx.delay_from_ns(lut_pin_swap_move_ns(j, l, bias_ns));
                    let pip_id = self.ctx.id(&pip_name);
                    let pip = self.ctx.dev.add_pip(
                        pip_id,
                        ids::LUTPERM,
                        item.imux[j],
                        wire,
                        delay,
                        Loc::new(loc.x, loc.y, 0),
                    );
                    self.ctx.resize_bindings();
                    assert_eq!(
                        pip.0 as i32,
                        self.ua.lut_swap_first_pip + self.ua.lut_swap_pip_allowed.len() as i32
                    );
                    if self.ua.pip_delay_by_index.len() <= pip.index() {
                        self.ua.pip_delay_by_index.resize(pip.index() + 1, 0.0);
                    }
                    self.ua.pip_delay_by_index[pip.index()] = delay;
                    self.ua
                        .lut_swap_pip_allowed
                        .push(if deranged && j == l { 0 } else { 1 });
                }
                self.ctx
                    .cell_mut(cell)
                    .bel_pins
                    .insert(LUT_INPUTS[l], vec![item.pseudo_pin[l]]);
            }
        }
        self.ua.lut_swap_cells = swap_cells;
        self.ua.lut_swap_active = true;
        self.ctx.log.info(format!(
            "agrv2k: LUT pin swap ON: {} swappable slice(s), {} pseudo pip(s), move bias {bias_ns:.3} ns",
            self.ua.lut_swap_cells.len() as i32,
            self.ua.lut_swap_pip_allowed.len() as i32
        ));
        for (reason, count) in &frozen_cells {
            self.ctx.log.info(format!(
                "agrv2k: LUT pin swap froze {count} slice(s): {reason}"
            ));
        }
        for (reason, count) in &frozen_pins {
            self.ctx.log.info(format!(
                "agrv2k: LUT pin swap froze {count} input pin(s): {reason}"
            ));
        }
        Ok(())
    }

    /// `finish_lut_pin_swap` (line 18519): called first in postRoute().
    /// Translates the router's choice of physical IMUX into an ordinary
    /// identity-mapped cell (ports + INIT) and strips the pseudo wires.
    pub fn finish_lut_pin_swap(&mut self) -> Result<()> {
        if !self.ua.lut_swap_active {
            return Ok(());
        }
        let (mut swapped, mut moved_inputs) = (0, 0);
        let swap_cells = self.ua.lut_swap_cells.clone();
        for item in &swap_cells {
            let cell = item.cell.expect("swap cell");
            let ports = LUT_INPUTS;
            let old_nets: [Option<NetIdx>; 4] =
                std::array::from_fn(|k| self.ctx.get_port(cell, ports[k]));
            let mut perm = [-1i32; 4];
            let mut used: u32 = 0;
            for l in 0..4 {
                if item.logical_mask & (1 << l) == 0 {
                    continue;
                }
                let net = self.ctx.bound_wire_net(item.pseudo[l]);
                let Some(net) = net.filter(|&n| Some(n) == old_nets[l]) else {
                    bail!(
                        "agrv2k: LUT pin swap: '{}'.{} is not routed to its pseudo sink",
                        self.ctx.cell_name(cell),
                        self.ctx.s(ports[l])
                    );
                };
                let pip = self
                    .ctx
                    .net(net)
                    .wires
                    .get(&item.pseudo[l])
                    .expect("pseudo sink in the net's wires")
                    .pip;
                let mut physical: i32 = -1;
                if pip.is_some() {
                    for j in 0..4 {
                        if item.pool_mask & (1 << j) != 0
                            && self.ctx.dev.pip(pip).src == item.imux[j]
                        {
                            physical = j as i32;
                        }
                    }
                }
                if physical < 0 || used & (1 << physical) != 0 {
                    bail!(
                        "agrv2k: LUT pin swap: '{}'.{} reached no unique eligible IMUX",
                        self.ctx.cell_name(cell),
                        self.ctx.s(ports[l])
                    );
                }
                if self.ctx.bound_wire_net(item.imux[physical as usize]) != Some(net) {
                    bail!(
                        "agrv2k: LUT pin swap: '{}' physical IMUX {} is not owned by net '{}'",
                        self.ctx.cell_name(cell),
                        self.ctx.wire_name(item.imux[physical as usize]),
                        self.ctx.net_name(net)
                    );
                }
                perm[l] = physical;
                used |= 1 << physical;
            }
            for k in 0..4 {
                if perm[k] < 0 && old_nets[k].is_some() {
                    // a frozen connected input keeps its pin
                    if used & (1 << k) != 0 {
                        bail!(
                            "agrv2k: LUT pin swap: '{}' frozen input {} was taken",
                            self.ctx.cell_name(cell),
                            self.ctx.s(ports[k])
                        );
                    }
                    perm[k] = k as i32;
                    used |= 1 << k;
                }
            }
            for p in perm.iter_mut() {
                if *p < 0 {
                    // an unconnected logical input takes a leftover physical pin
                    let mut j = 0;
                    while used & (1 << j) != 0 {
                        j += 1;
                    }
                    *p = j;
                    used |= 1 << j;
                }
            }
            for l in 0..4 {
                if item.logical_mask & (1 << l) != 0 {
                    self.unbind_wire(item.pseudo[l])?;
                }
            }
            for &port in &ports {
                self.ctx.cell_mut(cell).bel_pins.insert(port, vec![port]);
            }
            if perm.iter().enumerate().all(|(k, &p)| p == k as i32) {
                continue;
            }
            let init = self.ctx.cell(cell).params.get(&ids::INIT);
            assert!(init.is_some());
            let old_init = (init.unwrap().as_int64() as u64) & 0xffff;
            let new_init = permute_lut_init(old_init, &perm);
            for k in 0..4 {
                if old_nets[k].is_some() {
                    self.ctx.disconnect_port(cell, ports[k]);
                }
            }
            for k in 0..4 {
                if let Some(n) = old_nets[k] {
                    self.ctx.connect_port(cell, ports[perm[k] as usize], n);
                    if perm[k] != k as i32 {
                        moved_inputs += 1;
                    }
                }
            }
            let perm_text: String = perm.iter().map(|&p| char::from(b'0' + p as u8)).collect();
            {
                let ci = self.ctx.cell_mut(cell);
                ci.params
                    .insert(ids::INIT, Property::int(new_init as i64, 16));
                ci.attrs.insert(
                    ids::AGRV2K_LUT_PIN_PERM,
                    Property::string(perm_text.clone()),
                );
                ci.attrs.insert(
                    ids::AGRV2K_LUT_PRESWAP_INIT,
                    Property::int(old_init as i64, 16),
                );
            }
            let bel = self.ctx.cell(cell).bel;
            for k in 0..4 {
                if let Some(n) = old_nets[k] {
                    let pin = ports[perm[k] as usize];
                    if self
                        .ctx
                        .bound_wire_net(self.ctx.bel_pin_wire_checked(bel, pin)?)
                        != Some(n)
                    {
                        bail!(
                            "agrv2k: LUT pin swap: '{}'.{} lost its route",
                            self.ctx.cell_name(cell),
                            self.ctx.s(pin)
                        );
                    }
                }
            }
            swapped += 1;
            if self.ctx.debug {
                self.ctx.log.info(format!(
                    "agrv2k: LUT pin swap: '{}' perm {perm_text} INIT {:04x} -> {:04x}",
                    self.ctx.cell_name(cell),
                    old_init as u32,
                    new_init as u32
                ));
            }
        }
        self.ua.lut_swap_active = false;
        self.ctx.log.info(format!(
            "agrv2k: LUT pin swap rewrote {swapped} slice(s), moved {moved_inputs} input(s) (of {} swappable slice(s))",
            self.ua.lut_swap_cells.len() as i32
        ));
        Ok(())
    }
}
