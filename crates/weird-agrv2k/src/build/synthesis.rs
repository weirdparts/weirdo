//! Synthesize the project, account for memory fallback and lower clock domains.
use super::*;

impl Builder<'_> {
    pub(super) fn synthesize(&mut self, plan: &BuildPlan, st: &State) -> Result<Synthesized, Fail> {
        let req = self.req;
        let p = &req.project;
        let sources = &p.sources;
        let BuildPlan {
            setup,
            base,
            tmp,
            pcf,
            ..
        } = plan;
        let mut env = setup.env.clone();
        let t_front = Instant::now();
        let snapshot = if setup.native_enable {
            st.enable_snapshot.clone()
        } else {
            None
        };

        let fopts = FrontOptions {
            sources: sources.clone(),
            top: p.top.clone(),
            pcf: p.pcf.clone().filter(|_| pcf.is_some()),
            device: Some(p.device.clone()),
            synth_dir: req.data_dir.join("synth"),
            data_dir: self.chipdb(),
            work_dir: tmp.clone(),
            hard_carry: p.uarch && !st.no_hard_carry,
            native_clock_enable: setup.native_enable,
            async_clear_reset: false,
            no_async_clear_reset: false,
            release_strict: true,
            pin: None,
            strict_memory_lowering: false,
            allow_memory_lowering: false,
            allow_unconstrained_pads: false,
            enable_snapshot: snapshot.clone(),
            excluded_enable_groups: if setup.native_enable {
                st.excluded_groups.clone()
            } else {
                Vec::new()
            },
            fallback_stages: st.fallback_stages.clone(),
            env: FrontEnv::from_vars(self.osenv.clone()),
        };
        if snapshot.is_none() {
            let names: Vec<String> = sources
                .iter()
                .map(|s| {
                    s.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            self.print(format!(
                "[build] synth: yosys -q -c synth_pads.tcl {}",
                names.join(" ")
            ));
        }
        let mut fo = match front::run_front(&fopts) {
            Ok(f) => f,
            Err(e) => {
                self.report.add_phase("front", t_front.elapsed());
                return Err(self.fail(format!("{e:#}")));
            }
        };
        self.report.add_phase("front", t_front.elapsed());
        let mut native_enable = setup.native_enable;
        let mut state_after = st.clone();
        let memory_restart = fo.native_enable != native_enable;
        let mut async_clear = setup.async_clear;
        // Replay the front end's messages in the Python's order.
        let mut pre = Vec::new();
        let mut vendor = Vec::new();
        let mut selective = Vec::new();
        let mut pad_lines = Vec::new();
        let mut bram_lines = Vec::new();
        let mut pinned = Vec::new();
        for line in &fo.log {
            if line.starts_with("[build] qualified output-pad presentation") {
                vendor.push(line.clone());
            } else if line.starts_with("[build] native clock-enable selective retry: lowered") {
                selective.push(line.clone());
            } else if line.starts_with("[build] pinned ") {
                pinned.push(line.clone());
            } else if line.starts_with("pad_isolate:") {
                if !line.contains("inserted 0 ") {
                    pad_lines.push(format!("[build] {line}"));
                }
            } else if line.starts_with("bram_pin_buffer:") {
                if !line.contains("inserted 0 ") {
                    bram_lines.push(format!("[build] {line}"));
                }
            } else if line.starts_with("[build] ")
                || (line.starts_with("AGRV2K WARNING: ")
                    && line.contains("did NOT map to the ALTA_BRAM9K"))
            {
                pre.push(line.clone());
            }
        }
        for line in pre {
            let restart = line == "[build] logic memory: using register data-logic enables";
            self.print(line);
            if restart && memory_restart {
                // _cmd_build_once recursion with register data-logic enables.
                state_after.no_native_clock_enable = true;
                state_after.enable_snapshot = None;
                state_after.excluded_groups.clear();
                state_after
                    .fallback_stages
                    .push("logic_memory_data_enable".into());
                let again = match self.setup(&state_after) {
                    Ok(s) => s,
                    Err(e) => return Err(self.fail(e)),
                };
                for l in &again.lines {
                    self.print(l.clone());
                }
                let names: Vec<String> = sources
                    .iter()
                    .map(|s| {
                        s.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect();
                self.print(format!(
                    "[build] synth: yosys -q -c synth_pads.tcl {}",
                    names.join(" ")
                ));
                env = again.env;
                if p.uarch && !st.no_hard_carry {
                    env.insert("AGRV2K_HW_CARRY".into(), "1".into());
                }
                if let Some(pcf) = pcf {
                    env.insert("AGRV2K_PCF_JSON".into(), front::pcf::pcf_json(pcf));
                    for k in [
                        "AGRV2K_PHYSICAL_IO",
                        "AGRV2K_LEDPADS",
                        "AGRV2K_PADFEED_TOP",
                        "AGRV2K_HARDEN_PADFEED",
                    ] {
                        env.insert(k.into(), "1".into());
                    }
                }
                native_enable = false;
                async_clear = again.async_clear;
            }
        }
        state_after.fallback_stages = fo.fallback_stages.clone();
        if native_enable {
            state_after.enable_snapshot = fo.enable_snapshot.clone();
        }
        if async_clear && !fo.async_clear {
            async_clear = false;
            env.remove("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR");
        }
        if let Some(pcf) = pcf {
            self.print(format!(
                "[build] pcf-bind: pcf_bind_json {}.json {} chipdb",
                base,
                front::pcf::pcf_json(pcf)
            ));
        }
        for line in vendor {
            self.print(line);
        }
        if let Some(slice) = &fo.vendor_out_slice
            && env.get("AGRV2K_VENDOR_OUT_SLICE") != Some(slice)
        {
            env.insert("AGRV2K_VENDOR_OUT_SLICE".into(), slice.clone());
            if let Err(e) = self.policy(&env) {
                self.print(e);
                return Err(
                    self.fail("build claim-policy preflight failed after output-pad composition")
                );
            }
        }
        for line in selective {
            self.print(line);
        }
        if fo.bram_narrow_write {
            env.insert("AGRV2K_BRAM_NARROW_WRITE".into(), "1".into());
            self.print(
                "[build] narrow BRAM Port-A write present (x9/x4/x1, dynamic WeA): DataIn replication and packer lane keep on (default; AGRV2K_NO_BRAM_NARROW_WRITE=1 turns them off); bitgen admits only the board-proven modes",
            );
        }
        self.print(format!("[build] qin: qin_pack {base}.json"));
        self.print(format!("[build] pad-isolate: pad_isolate {base}.json"));
        for line in pad_lines {
            self.print(line);
        }
        self.print(format!(
            "[build] bram-pin-buffer: bram_pin_buffer {base}.json"
        ));
        for line in bram_lines {
            self.print(line);
        }
        for line in pinned {
            self.print(line);
        }

        let dual_pin = fo.netlist.value["modules"]["top"]["cells"]
            .as_object()
            .is_some_and(|cells| {
                cells
                    .values()
                    .any(|c| c["type"] == crate::clockbram::split::SECOND_CELL)
            });
        if dual_pin {
            env.insert(
                crate::clockbram::enable_entry::CLOCK_OPTION.into(),
                "1".into(),
            );
        }
        let triple = dual_pin
            && fo.netlist.value["modules"]["top"]["cells"]
                .as_object()
                .is_some_and(|cells| cells.values().any(|c| c["type"] == "MCU_BUS_CLOCK"));
        let split_other_inputs =
            crate::clockbram::split::lower(&mut fo.netlist.value, &Self::options(&env))
                .map_err(|e| self.fail(e.to_string()))?;
        if dual_pin || !split_other_inputs.is_empty() {
            std::fs::write(
                &fo.path,
                pyjson::dumps(&fo.netlist.value, pyjson::Style::Default),
            )
            .map_err(|e| self.fail(e.to_string()))?;
            if triple {
                self.print("[build] independent PIN21, PIN5 and 10 MHz system clocks");
            } else if split_other_inputs.len() > 1 {
                self.print("[build] split18: per-site RAM clock order");
            } else if let Some(&input) = split_other_inputs.first() {
                self.print(format!(
                    "[build] split18: RAM Clk{input} on {}, Clk{} on PIN21",
                    if dual_pin {
                        "PIN5"
                    } else {
                        "10 MHz system clock"
                    },
                    1 - input
                ));
            } else {
                self.print("[build] independent PIN21 and PIN5 register clocks");
            }
        }

        // Any explicit lower-site PIN21 RAM gets the four clock
        // branches. Leave existing Y4 and processor graphs unchanged.
        if env.get("AGRV2K_PIN_CLOCK0").is_some_and(|v| v == "1")
            && fo.netlist.value["modules"]["top"]["cells"]
                .as_object()
                .is_some_and(|m| {
                    m.values().any(|c| {
                        c["type"] == "ALTA_BRAM9K" && c["attributes"]["BEL"] != "X13Y4_BRAM"
                    })
                })
        {
            env.insert(
                crate::validate::clock_resources::EXTERNAL_SITES.into(),
                "1".into(),
            );
        }

        let prefer_constrained =
            !triple && split_other_inputs.len() == 1 && split_other_inputs.contains(&1);
        Ok(Synthesized {
            fo,
            env,
            state_after,
            native_enable,
            async_clear,
            prefer_constrained,
        })
    }
}
