use super::*;

impl Arch {
    /// `bind_fabric_ahb_independent_control_sources` (line 16529): reserve
    /// the eleven witnessed request-control source BELs before ordinary
    /// placement.
    pub fn bind_fabric_ahb_independent_control_sources(&mut self) -> Result<()> {
        let mut bound = 0;
        for control in self.ctx.cell_list() {
            if !is_fabric_ahb_request_control(&self.ctx, control) {
                continue;
            }
            let net = self.ctx.get_port(control, ids::DOUT);
            if !is_exact_fabric_ahb_independent_ff(&self.ctx, control, net) {
                continue;
            }
            let net = net.expect("exact control has a DOUT net");
            let signal = fabric_ahb_request_signal(&self.ctx, control).unwrap_or("(null)");
            let expected_bel = fabric_ahb_independent_source_bel(&self.ctx, control);
            let driver = self
                .ctx
                .net(net)
                .driver
                .expect("exact control net has a driver")
                .cell;
            let exact_bel = expected_bel.map_or(BelId::NONE, |name| self.ctx.bel_by_name_str(name));
            if exact_bel.is_none() {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: exact fabric AHB master request control source BEL is absent for '{signal}'"
                )));
            }
            if self.ctx.cell(driver).bel.is_none() {
                if !self.check_bel_avail(exact_bel) {
                    return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                        "agrv2k: exact fabric AHB master request control source BEL is unavailable for '{signal}'"
                    )));
                }
                self.bind_bel(exact_bel, driver, Strength::Locked);
                if !self.ua_is_bel_location_valid(exact_bel, true) {
                    return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                        "agrv2k: exact fabric AHB master request control source BEL is illegal for '{signal}'"
                    )));
                }
            } else if self.ctx.cell(driver).bel != exact_bel {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: exact fabric AHB master request control source is misplaced for '{signal}'"
                )));
            }
            // This pack-time binding supersedes the source attribute. Leaving
            // it would make generic constraint processing bind the cell again.
            self.ctx.cell_mut(driver).attrs.remove(&ids::BEL);
            bound += 1;
        }
        if bound != 0 && bound != 11 {
            return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                "agrv2k: exact fabric AHB master request control source binding is incomplete ({bound}/11)"
            )));
        }
        if bound != 0 {
            self.ctx
                .log
                .info("agrv2k: reserved all 11 exact independent request-control source BELs before ordinary placement");
        }
        Ok(())
    }

    /// Bind `net`'s source wire if free; a foreign owner is `conflict`.
    fn lock_source_wire(
        &mut self,
        source: WireId,
        net: NetIdx,
        conflict: impl FnOnce() -> String,
    ) -> Result<()> {
        match self.ctx.bound_wire_net(source) {
            None => self.bind_wire(source, net, Strength::Locked),
            Some(owner) if owner != net => Err(anyhow!(conflict())),
            Some(_) => Ok(()),
        }
    }

    /// `lock_fabric_ahb_independent_controls` (line 16578).
    pub fn lock_fabric_ahb_independent_controls(&mut self) -> Result<()> {
        let mut routes: BTreeMap<String, Vec<Edge>> = BTreeMap::new();
        let mut csv = Csv::open(self.path("mcu_slave_ahb_request_control_independent_paths.csv"))?;
        csv.next()?;
        while csv.next()? {
            if csv.at(0).is_empty() {
                continue;
            }
            routes.entry(csv.at(0).to_string()).or_default().push(Edge {
                step: to_int(csv.at(1), -1),
                src: csv.at(2).to_string(),
                dst: csv.at(3).to_string(),
            });
        }
        if routes.len() != 11 {
            return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                "agrv2k: fabric AHB master request control route table has {}/11 signals",
                routes.len() as i32
            )));
        }
        for (signal, edges) in routes.iter_mut() {
            sort_edges(edges);
            if !edges_continuous(edges) {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: discontinuous fabric AHB master request control route for {signal}"
                )));
            }
        }

        let (mut locked, mut locked_nets) = (0, 0);
        for control in self.ctx.cell_list() {
            if !is_fabric_ahb_request_control(&self.ctx, control) {
                continue;
            }
            let net = self.ctx.get_port(control, ids::DOUT);
            if !is_exact_fabric_ahb_independent_ff(&self.ctx, control, net) {
                continue; // shared-safe-low oracle: leave its qualified tree to router2
            }
            let net = net.expect("exact control has a DOUT net");
            let signal = fabric_ahb_request_signal(&self.ctx, control);
            let Some(edges) = signal.and_then(|s| routes.get(s)).filter(|e| !e.is_empty()) else {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: no exact independent fabric AHB master request control route for '{}'",
                    self.ctx.cell_name(control)
                )));
            };
            let signal = signal.unwrap_or("(null)");
            let driver_ref = self
                .ctx
                .net(net)
                .driver
                .expect("exact control net has a driver");
            let driver = driver_ref.cell;
            if self.ctx.cell(driver).bel.is_none() {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: exact fabric AHB master request control source was not reserved before placement for '{signal}'"
                )));
            }
            if self.ctx.cell(control).bel.is_none() || self.ctx.cell(driver).bel.is_none() {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: fabric AHB master request control '{}' is unplaced before route lock",
                    self.ctx.cell_name(control)
                )));
            }
            let source = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(driver).bel, driver_ref.port)?;
            let target = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(control).bel, ids::DOUT)?;
            if self.ctx.wire_name(source) != edges[0].src
                || self.ctx.wire_name(target) != edges[edges.len() - 1].dst
            {
                return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                    "agrv2k: exact fabric AHB master request control route endpoints disagree for '{signal}'"
                )));
            }
            self.lock_source_wire(source, net, || {
                format!("agrv2k: exact fabric AHB master request control route source conflicts for '{signal}'")
            }).map_err(|e| crate::pnr::FailureKind::Hardware.error(e))?;
            for edge in edges {
                let pip = self
                    .ctx
                    .pip_by_name_str(&format!("{}.{}", edge.src, edge.dst));
                if pip.is_none() {
                    return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                        "agrv2k: exact fabric AHB master request control pip is absent: {} -> {}",
                        edge.src, edge.dst
                    )));
                }
                let dst = self.ctx.dev.pip(pip).dst;
                let owner = self.ctx.bound_wire_net(dst);
                if owner == Some(net) {
                    continue;
                }
                if owner.is_some() || !self.check_pip_avail_for_net(pip, Some(net)) {
                    return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                        "agrv2k: exact fabric AHB master request control route conflicts at {} -> {}",
                        edge.src,
                        edge.dst
                    )));
                }
                self.bind_pip(pip, net, Strength::Locked)?;
                locked += 1;
            }
            locked_nets += 1;
        }
        if locked_nets != 0 && locked_nets != 11 {
            return Err(crate::pnr::FailureKind::Hardware.error(format_args!(
                "agrv2k: exact fabric AHB master request control composition is incomplete ({locked_nets}/11)"
            )));
        }
        if locked_nets != 0 {
            self.ctx.log.info(format!(
                "agrv2k: pre-routed 11 exact independent request-control nets over {locked} pips"
            ));
        }
        Ok(())
    }

    /// Read a one-signal route table: rows naming another signal are
    /// `unexpected` errors, empty first fields are skipped.
    fn read_single_signal_edges(
        &self,
        file: &str,
        signal: &str,
        unexpected: &str,
    ) -> Result<Vec<Edge>> {
        let mut edges = Vec::new();
        let mut csv = Csv::open(self.path(file))?;
        csv.next()?;
        while csv.next()? {
            if csv.at(0).is_empty() {
                continue;
            }
            if csv.at(0) != signal {
                bail!("{unexpected}: {}", csv.at(0));
            }
            edges.push(Edge {
                step: to_int(csv.at(1), -1),
                src: csv.at(2).to_string(),
                dst: csv.at(3).to_string(),
            });
        }
        sort_edges(&mut edges);
        Ok(edges)
    }

    /// The `MCU_DOUT` cell of HADDR lane `bit` whose DOUT net satisfies
    /// `exact`, with that net; two are `multiple`.
    fn exact_haddr_payload(
        &self,
        bit_wanted: i32,
        exact: fn(&Ctx, Option<NetIdx>) -> bool,
        multiple: &str,
    ) -> Result<Option<(CellIdx, NetIdx)>> {
        let mut found: Option<(CellIdx, NetIdx)> = None;
        for cell in self.ctx.cell_list() {
            if self.ctx.cell(cell).ty != ids::MCU_DOUT {
                continue;
            }
            let mut bit = -1;
            let lane = mcu_dout_lane(self.ctx.cell_name(cell), &mut bit);
            if lane != McuDoutLane::Shaddr || bit != bit_wanted {
                continue;
            }
            let candidate = self.ctx.get_port(cell, ids::DOUT);
            if exact(&self.ctx, candidate) {
                if found.is_some() {
                    bail!("{multiple}");
                }
                found = Some((cell, candidate.expect("exact register has a net")));
            }
        }
        Ok(found)
    }

    /// Bind an unplaced exact source register to `bel_name` (the shared tail
    /// of the HADDR[2] and HADDR[29] locks).
    fn bind_exact_source(
        &mut self,
        driver: CellIdx,
        bel_name: &str,
        unavailable: &str,
        illegal: &str,
    ) -> Result<()> {
        if self.ctx.cell(driver).bel.is_none() {
            let exact_bel = self.ctx.bel_by_name_str(bel_name);
            if exact_bel.is_none() || !self.check_bel_avail(exact_bel) {
                bail!("{unavailable}");
            }
            self.bind_bel(exact_bel, driver, Strength::Locked);
            if !self.ua_is_bel_location_valid(exact_bel, true) {
                bail!("{illegal}");
            }
            self.ctx.cell_mut(driver).attrs.remove(&ids::BEL);
        }
        Ok(())
    }

    /// `lock_fabric_ahb_haddr2_dynamic` (line 16684).
    pub fn lock_fabric_ahb_haddr2_dynamic(&mut self) -> Result<()> {
        let edges = self.read_single_signal_edges(
            "mcu_slave_ahb_haddr2_dynamic_paths.csv",
            "slave_ahb_haddr[2]",
            "agrv2k: unexpected signal in exact dynamic HADDR[2] route table",
        )?;
        if edges.len() != 5 {
            bail!(
                "agrv2k: exact dynamic HADDR[2] route table has {}/5 edges",
                edges.len() as i32
            );
        }
        if !edges_continuous(&edges) {
            bail!("agrv2k: discontinuous exact dynamic HADDR[2] route table");
        }

        let Some((payload, net)) = self.exact_haddr_payload(
            2,
            is_exact_fabric_ahb_haddr2_register,
            "agrv2k: multiple exact dynamic HADDR[2] endpoints",
        )?
        else {
            return Ok(());
        };

        let driver_ref = self
            .ctx
            .net(net)
            .driver
            .expect("exact register net has a driver");
        let driver = driver_ref.cell;
        self.bind_exact_source(
            driver,
            "X18Y9_SLICE15",
            "agrv2k: exact dynamic HADDR[2] source BEL is unavailable",
            "agrv2k: exact dynamic HADDR[2] source BEL is illegal",
        )?;
        if self.ctx.cell(payload).bel.is_none() || self.ctx.cell(driver).bel.is_none() {
            bail!("agrv2k: exact dynamic HADDR[2] endpoints are unplaced before route lock");
        }
        let source = self
            .ctx
            .bel_pin_wire_checked(self.ctx.cell(driver).bel, driver_ref.port)?;
        let target = self
            .ctx
            .bel_pin_wire_checked(self.ctx.cell(payload).bel, ids::DOUT)?;
        if self.ctx.wire_name(source) != edges[0].src
            || self.ctx.wire_name(target) != edges[edges.len() - 1].dst
        {
            bail!("agrv2k: exact dynamic HADDR[2] route endpoints disagree");
        }
        self.lock_source_wire(source, net, || {
            "agrv2k: exact dynamic HADDR[2] source wire conflicts".to_string()
        })?;
        let mut locked = 0;
        for edge in &edges {
            let pip = self
                .ctx
                .pip_by_name_str(&format!("{}.{}", edge.src, edge.dst));
            if pip.is_none() {
                bail!(
                    "agrv2k: exact dynamic HADDR[2] pip is absent: {} -> {}",
                    edge.src,
                    edge.dst
                );
            }
            let dst = self.ctx.dev.pip(pip).dst;
            let owner = self.ctx.bound_wire_net(dst);
            if owner == Some(net) {
                continue;
            }
            if owner.is_some() || !self.check_pip_avail_for_net(pip, Some(net)) {
                bail!(
                    "agrv2k: exact dynamic HADDR[2] route conflicts at {} -> {}",
                    edge.src,
                    edge.dst
                );
            }
            self.bind_pip(pip, net, Strength::Locked)?;
            locked += 1;
        }
        self.ctx.log.info(format!(
            "agrv2k: pre-routed one exact dynamic HADDR[2] net over {locked} pips"
        ));
        Ok(())
    }

    /// `lock_fabric_ahb_haddr01_hsize_branches` (line 16774): extend the
    /// exact `HSIZE[0]`/`HSIZE[2]` nets to `HADDR[0]`/`HADDR[1]` along the retained
    /// suffixes.
    pub fn lock_fabric_ahb_haddr01_hsize_branches(&mut self) -> Result<()> {
        let mut routes: BTreeMap<i32, Vec<Edge>> = BTreeMap::new();
        let mut csv = Csv::open(self.path("mcu_slave_ahb_request_payload_paths.csv"))?;
        csv.next()?;
        while csv.next()? {
            let bit = match csv.at(0) {
                "slave_ahb_haddr[0]" => 0,
                "slave_ahb_haddr[1]" => 1,
                _ => -1,
            };
            if bit >= 0 {
                routes.entry(bit).or_default().push(Edge {
                    step: to_int(csv.at(1), -1),
                    src: csv.at(2).to_string(),
                    dst: csv.at(3).to_string(),
                });
            }
        }
        let junctions = ["X14Y10_RMUX93", "X15Y10_RMUX56"];
        for bit in 0..2 {
            let edges = routes.entry(bit).or_default();
            sort_edges(edges);
            if edges.len() != if bit == 0 { 4 } else { 5 } {
                bail!("agrv2k: exact HADDR[{bit}] branch table is incomplete");
            }
            if !edges_continuous(edges) {
                bail!("agrv2k: discontinuous exact HADDR[{bit}] branch table");
            }
        }

        let mut payload: [Option<CellIdx>; 2] = [None, None];
        let mut controls: [Option<CellIdx>; 2] = [None, None];
        for cell in self.ctx.cell_list() {
            let ty = self.ctx.cell(cell).ty;
            if ty == ids::MCU_SLAVE_AHB_HSIZE0 {
                controls[0] = Some(cell);
            }
            if ty == ids::MCU_SLAVE_AHB_HSIZE2 {
                controls[1] = Some(cell);
            }
            if ty == ids::MCU_DOUT {
                let mut lane_bit = -1;
                let lane = mcu_dout_lane(self.ctx.cell_name(cell), &mut lane_bit);
                if lane == McuDoutLane::Shaddr && (0..2).contains(&lane_bit) {
                    payload[lane_bit as usize] = Some(cell);
                }
            }
        }
        let (Some(p0), Some(p1), Some(c0), Some(c1)) =
            (payload[0], payload[1], controls[0], controls[1])
        else {
            return Ok(());
        };
        let payload = [p0, p1];
        let controls = [c0, c1];
        let net0 = self.ctx.get_port(p0, ids::DOUT);
        let net1 = self.ctx.get_port(p1, ids::DOUT);
        if net0 != self.ctx.get_port(c0, ids::DOUT) || net1 != self.ctx.get_port(c1, ids::DOUT) {
            return Ok(()); // non-SRAM profiles leave these lanes to the normal router
        }

        let mut locked = 0;
        for bit in 0..2usize {
            let net = self.ctx.get_port(payload[bit], ids::DOUT);
            if !is_exact_fabric_ahb_independent_ff(&self.ctx, controls[bit], net) {
                bail!("agrv2k: HADDR[{bit}] branch is not on its exact HSIZE net");
            }
            let net = net.expect("exact control has a DOUT net");
            let target = self
                .ctx
                .bel_pin_wire_checked(self.ctx.cell(payload[bit]).bel, ids::DOUT)?;
            let edges = &routes[&(bit as i32)];
            let first = edges.iter().position(|e| e.src == junctions[bit]);
            let Some(first) =
                first.filter(|_| self.ctx.wire_name(target) == edges[edges.len() - 1].dst)
            else {
                bail!("agrv2k: exact HADDR[{bit}]/HSIZE branch endpoints disagree");
            };
            let junction = self.ctx.wire_by_name_str(junctions[bit]);
            if junction.is_none() || self.ctx.bound_wire_net(junction) != Some(net) {
                bail!(
                    "agrv2k: exact HADDR[{bit}]/HSIZE branch junction is not owned by the control net"
                );
            }
            for edge in &edges[first..] {
                let pip = self
                    .ctx
                    .pip_by_name_str(&format!("{}.{}", edge.src, edge.dst));
                if pip.is_none() {
                    bail!(
                        "agrv2k: exact HADDR[{bit}]/HSIZE branch pip is absent: {} -> {}",
                        edge.src,
                        edge.dst
                    );
                }
                let dst = self.ctx.dev.pip(pip).dst;
                let owner = self.ctx.bound_wire_net(dst);
                if owner == Some(net) {
                    continue;
                }
                if owner.is_some() || !self.check_pip_avail_for_net(pip, Some(net)) {
                    bail!(
                        "agrv2k: exact HADDR[{bit}]/HSIZE branch conflicts at {} -> {}",
                        edge.src,
                        edge.dst
                    );
                }
                self.bind_pip(pip, net, Strength::Locked)?;
                locked += 1;
            }
        }
        self.ctx.log.info(format!(
            "agrv2k: extended exact HSIZE[0]/HSIZE[2] nets to HADDR[0]/HADDR[1] over {locked} witnessed pips"
        ));
        Ok(())
    }

    /// `lock_fabric_ahb_haddr29_sram_base` (line 16860).
    pub fn lock_fabric_ahb_haddr29_sram_base(&mut self) -> Result<()> {
        let edges = self.read_single_signal_edges(
            "mcu_slave_ahb_haddr29_sram_base_paths.csv",
            "slave_ahb_haddr[29]",
            "agrv2k: unexpected signal in exact SRAM-base HADDR[29] route table",
        )?;
        if edges.len() != 4 {
            bail!(
                "agrv2k: exact SRAM-base HADDR[29] route table has {}/4 edges",
                edges.len() as i32
            );
        }
        if !edges_continuous(&edges) {
            bail!("agrv2k: discontinuous exact SRAM-base HADDR[29] route table");
        }

        let Some((payload, net)) = self.exact_haddr_payload(
            29,
            is_exact_fabric_ahb_haddr29_hsel_register,
            "agrv2k: multiple exact SRAM-base HADDR[29] endpoints",
        )?
        else {
            return Ok(());
        };

        let driver_ref = self
            .ctx
            .net(net)
            .driver
            .expect("exact register net has a driver");
        let driver = driver_ref.cell;
        self.bind_exact_source(
            driver,
            "X14Y7_SLICE14",
            "agrv2k: exact SRAM-base HADDR[29]/HSEL source BEL is unavailable",
            "agrv2k: exact SRAM-base HADDR[29]/HSEL source BEL is illegal",
        )?;
        if self.ctx.cell(payload).bel.is_none() || self.ctx.cell(driver).bel.is_none() {
            bail!("agrv2k: exact SRAM-base HADDR[29] endpoints are unplaced before route lock");
        }
        let source = self
            .ctx
            .bel_pin_wire_checked(self.ctx.cell(driver).bel, driver_ref.port)?;
        let target = self
            .ctx
            .bel_pin_wire_checked(self.ctx.cell(payload).bel, ids::DOUT)?;
        if self.ctx.wire_name(source) != edges[0].src
            || self.ctx.wire_name(target) != edges[edges.len() - 1].dst
        {
            bail!("agrv2k: exact SRAM-base HADDR[29] route endpoints disagree");
        }
        self.lock_source_wire(source, net, || {
            "agrv2k: exact SRAM-base HADDR[29]/HSEL source wire conflicts".to_string()
        })?;
        let mut locked = 0;
        for edge in &edges {
            let pip = self
                .ctx
                .pip_by_name_str(&format!("{}.{}", edge.src, edge.dst));
            if pip.is_none() {
                bail!(
                    "agrv2k: exact SRAM-base HADDR[29] pip is absent: {} -> {}",
                    edge.src,
                    edge.dst
                );
            }
            let dst = self.ctx.dev.pip(pip).dst;
            let owner = self.ctx.bound_wire_net(dst);
            if owner == Some(net) {
                continue; // the first HSEL/HADDR[29] edge is deliberately shared
            }
            if owner.is_some() || !self.check_pip_avail_for_net(pip, Some(net)) {
                bail!(
                    "agrv2k: exact SRAM-base HADDR[29] route conflicts at {} -> {}",
                    edge.src,
                    edge.dst
                );
            }
            self.bind_pip(pip, net, Strength::Locked)?;
            locked += 1;
        }
        self.ctx.log.info(format!(
            "agrv2k: extended exact HSEL net to SRAM-base HADDR[29] over {locked} new pips"
        ));
        Ok(())
    }
}
