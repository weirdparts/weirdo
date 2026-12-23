//! Exclusive ownership and locking of the bounded PIN21 clock-buffer input.
use super::*;
use crate::clockbram::{enable_entry, pin_entry};
use anyhow::{bail, ensure};

impl Arch {
    pub fn prepare_pin_clock_entry(&mut self, phase: &str) -> Result<()> {
        self.prepare_clock_input(phase, false)?;
        self.prepare_clock_input(phase, true)
    }

    fn prepare_clock_input(&mut self, phase: &str, enable: bool) -> Result<()> {
        let primary = pin_entry::Buffer::select(self.ctx.env.get(pin_entry::BUFFER_OPTION))?;
        let route = enable_entry::Pin5::select(
            self.ctx.env.get("AGRV2K_PIN_ENABLE5"),
            self.ctx.env.get(enable_entry::CLOCK_OPTION),
            primary,
            self.ctx.env.get(enable_entry::SECOND_BUFFER_OPTION),
        )?;
        let (pad_bel, wires, input_port): (&str, &[&str], &str) = if enable {
            let Some(secondary) = route else {
                return Ok(());
            };
            (enable_entry::PAD_BEL, &secondary.wires(), secondary.port())
        } else {
            (pin_entry::PAD_BEL, &primary.wires(), "I")
        };
        let entry = if enable {
            &self.ua.pin_enable_entry
        } else {
            &self.ua.pin_clock_entry
        };
        if entry.is_none() {
            return Ok(());
        }
        let cells: Vec<_> = self
            .ctx
            .cell_list()
            .into_iter()
            .filter(|&c| self.ctx.s(self.ctx.cell(c).ty) == pin_entry::CELL)
            .collect();
        ensure!(cells.len() <= 1, "PIN21 clock buffer has multiple cells");
        let mut owner = None;
        if let Some(&cell) = cells.first() {
            ensure!(
                !self
                    .ctx
                    .cell_list()
                    .iter()
                    .any(|&c| self.ctx.s(self.ctx.cell(c).ty).starts_with("MCU_")),
                "PIN21 clock profile does not admit processor connections"
            );
            let options = crate::Options::from_vars(
                [
                    "AGRV2K_DEVICE",
                    "AGRV2K_CLK_SEAM",
                    pin_entry::BUFFER_OPTION,
                    "AGRV2K_PIN_CLOCK_HZ",
                    "AGRV2K_PIN_CLOCK0",
                    "AGRV2K_PIN_ENABLE5",
                    enable_entry::CLOCK_OPTION,
                    enable_entry::RATE_OPTION,
                    enable_entry::SECOND_BUFFER_OPTION,
                    enable_entry::MODE_OPTION,
                    "AGRV2K_CORE_DIVIDER",
                    "AGRV2K_FAST_MHZ",
                ]
                .into_iter()
                .filter_map(|key| self.ctx.env.get(key).map(|value| (key, value))),
            );
            let hz = pin_entry::validate_options(&options)?;
            enable_entry::validate(&options)?;
            ensure!(
                enable_entry::Pin5::profile(&options)?.is_some()
                    == self.ua.pin_enable_entry.is_some(),
                "clock-enable profile changed"
            );
            ensure!(
                self.ctx.setting_f64("target_freq")? >= f64::from(hz),
                "PIN21 timing target is slower than the declared maximum input rate"
            );

            if let Some(rate) = options.env(enable_entry::RATE_OPTION) {
                ensure!(
                    self.ctx.setting_f64("target_freq")? >= f64::from(rate.parse::<u32>()?),
                    "PIN5 timing target is slower than the declared maximum input rate"
                );
            }

            let input = self
                .ctx
                .find_id(input_port)
                .context("clock-buffer input absent")?;
            let net = self
                .ctx
                .get_port(cell, input)
                .context("PIN21 clock buffer requires input I")?;
            let driver = self
                .ctx
                .net(net)
                .driver
                .context("PIN21 clock input has no pad driver")?;
            ensure!(
                driver.port == ids::O && self.ctx.cell(driver.cell).ty == ids::GENERIC_IOB,
                "PIN21 clock input requires the physical input pad"
            );
            let users = &self.ctx.net(net).users;
            ensure!(
                users.len() == 1 && users.iter().all(|(_, u)| u.cell == cell && u.port == input),
                "PIN21 clock input must exclusively feed its buffer"
            );
            let pad = self.ctx.bel_by_name_str(pad_bel);
            ensure!(pad.is_some(), "PIN21 input pad BEL absent");
            let ci = self.ctx.cell(driver.cell);
            ensure!(
                [ids::BEL, ids::NEXTPNR_BEL]
                    .iter()
                    .all(|key| ci.attrs.get(key).is_none_or(|v| v.as_string() == pad_bel)),
                "PIN21 clock input has conflicting pad placement"
            );
            if ci.bel.is_none() {
                ensure!(
                    self.check_bel_avail(pad),
                    "PIN21 clock input pad unavailable"
                );
                self.bind_bel(pad, driver.cell, Strength::Locked);
            }
            ensure!(
                self.ctx.cell(driver.cell).bel == pad
                    && self.ctx.bel_pin_wire_checked(pad, ids::O)?
                        == self.ctx.wire_by_name_str(wires[0]),
                "PIN21 clock input is on the wrong physical pad"
            );
            owner = Some(net);
        }
        let entry = if enable {
            self.ua.pin_enable_entry.as_ref()
        } else {
            self.ua.pin_clock_entry.as_ref()
        }
        .unwrap();
        ensure!(
            !entry.prepared || entry.owner == owner,
            "PIN21 clock-entry owner changed after preparation"
        );
        let pips = entry.pips.clone();
        let wire_ids = entry.wires.clone();
        // Preflight the complete corridor before installing any routing state.
        for &wire in &wire_ids {
            ensure!(
                self.ctx
                    .bound_wire_net(WireId(wire as u32))
                    .is_none_or(|n| Some(n) == owner),
                "PIN21 clock-entry wire has a foreign owner"
            );
        }
        if let Some(net) = owner {
            ensure!(
                self.ctx
                    .net(net)
                    .wires
                    .iter()
                    .all(|(w, _)| wire_ids.contains(&(w.0 as i32))),
                "PIN21 clock input departs its qualified corridor"
            );
            for &pip in &pips {
                ensure!(
                    self.ctx.bound_pip_net(pip).is_none_or(|n| n == net),
                    "PIN21 clock-entry PIP has a foreign owner"
                );
            }
        }
        let entry = if enable {
            self.ua.pin_enable_entry.as_mut()
        } else {
            self.ua.pin_clock_entry.as_mut()
        }
        .unwrap();
        entry.owner = owner;
        entry.prepared = true;
        if let Some(net) = owner {
            let root = self.ctx.wire_by_name_str(wires[0]);
            if self.ctx.bound_wire_net(root).is_none() {
                self.bind_wire(root, net, Strength::Locked)?;
            }
            for pip in pips {
                if self.ctx.bound_pip_net(pip) == Some(net) {
                    continue;
                }
                ensure!(
                    self.check_pip_avail_for_net(pip, Some(net)),
                    "PIN21 clock-entry PIP unavailable during {phase}"
                );
                self.bind_pip(pip, net, Strength::Locked)?;
            }
        }
        Ok(())
    }

    pub fn pin_clock_entry_pip_legal(&self, pip: PipId, net: Option<NetIdx>) -> bool {
        let p = self.ctx.dev.pip(pip);
        for entry in self
            .ua
            .pin_clock_entry
            .iter()
            .chain(self.ua.pin_enable_entry.iter())
        {
            if !entry.prepared {
                continue;
            }
            let touches =
                entry.wires.contains(&(p.src.0 as i32)) || entry.wires.contains(&(p.dst.0 as i32));
            if touches || net.is_some_and(|n| Some(n) == entry.owner) {
                return net.is_some() && net == entry.owner && entry.pips.contains(&pip);
            }
        }
        true
    }

    pub fn audit_pin_clock_entry(&self) -> Result<()> {
        for entry in self
            .ua
            .pin_clock_entry
            .iter()
            .chain(self.ua.pin_enable_entry.iter())
        {
            for &wire in &entry.wires {
                if self.ctx.bound_wire_net(WireId(wire as u32)) != entry.owner {
                    bail!("clock input corridor wire ownership is incomplete or foreign");
                }
            }
            for &pip in &entry.pips {
                ensure!(
                    self.ctx.bound_pip_net(pip) == entry.owner,
                    "clock input corridor PIP ownership is incomplete or foreign"
                );
            }
        }
        Ok(())
    }
}
