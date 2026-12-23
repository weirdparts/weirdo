//! Select the routing graph and configure placement for the synthesized design.
use super::*;

impl Builder<'_> {
    pub(super) fn configure_device(
        &mut self,
        plan: &BuildPlan,
        mut synthesized: Synthesized,
    ) -> Result<Device, Fail> {
        let p = &self.req.project;
        let pcf = &plan.pcf;
        let native_enable = synthesized.native_enable;
        let async_clear = synthesized.async_clear;
        let stages = &synthesized.state_after.fallback_stages;
        let fo = &mut synthesized.fo;
        let env = &mut synthesized.env;
        if crate::bram_multisite::count(&fo.netlist.value) > 1
            && !env.contains_key(crate::validate::clock_resources::EXTERNAL_SITES)
        {
            crate::bram_multisite::validate(&fo.netlist.value, &Self::options(env), false)
                .map_err(|e| self.fail(e.to_string()))?;
            env.insert("AGRV2K_BRAM_MULTISITE".into(), "1".into());
            env.insert("AGRV2K_BRAM_SITE_READ_PATHS".into(), "1".into());
            self.policy(env).map_err(|e| self.fail(e))?;
            self.print("[build] qualified two-array Q32 byte RAM: distinct Y4/Y3 placement and clock branches");
        }
        let live_portb = fo.live_portb;
        let live_direct_d = fo.direct_d_sites.is_some();
        if let Some(sites) = &fo.direct_d_sites {
            env.insert("AGRV2K_DIRECT_D".into(), "1".into());
            env.insert("AGRV2K_DIRECT_D_SITES".into(), sites.join(";"));
        }
        let set = |env: &Env0, k: &str| env.get(k).is_some_and(|v| !v.is_empty());
        if set(env, "AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT") {
            env.insert("AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT".into(), "1".into());
        }
        let mut name = if pcf.is_some() {
            "devdb_strict_pcf"
        } else {
            "devdb_strict"
        }
        .to_string();
        if live_portb {
            name += "_portb";
        }
        if live_direct_d {
            name += "_directd";
        }
        if set(env, "AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT") {
            name += "_x15y8s12exp";
        }
        if set(env, "AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT") {
            name += "_x14y11s8exp";
        }
        let is1 = |k: &str| env.get(k).map(String::as_str) == Some("1");
        if is1("AGRV2K_ALIAS_REPAIR") {
            name += "_aliasrepair";
        }
        if is1("AGRV2K_OWNERSHIP_GATE") {
            name += "_ownership";
        }
        if is1("AGRV2K_DISTANCE_GATE") {
            name += "_distance";
        }
        if is1("AGRV2K_ADJACENT_ROW_GATE") {
            name += "_adjrow";
        }
        if set(env, "AGRV2K_DECODE_UNIQUE_GATE") {
            name += "_decodeunique";
        }
        if set(env, "AGRV2K_NO_OMUX_PRESENT0") {
            name += "_noomuxpres";
        }
        if native_enable {
            name += "_native_enable";
        }
        if async_clear {
            name += "_async_clear";
        }
        let custom = self
            .osenv
            .get("AGRV2K_DEVDB")
            .filter(|s| !s.is_empty())
            .map(|s| {
                if stages.iter().any(|s| s == "data_logic_enable") {
                    PathBuf::from(format!("{s}_data_logic_enable"))
                } else {
                    PathBuf::from(s)
                }
            });
        // cli.py's emit list for the strict flow.
        let mut emit_env: Vec<String> = [
            "AGRV2K_CONDUCTION_GATE=1",
            "AGRV2K_HW_CARRY=1",
            "AGRV2K_LEDPADS=1",
            "AGRV2K_STRICT_GATE=1",
            "AGRV2K_XBAR_CONDUCT=1",
            "AGRV2K_CLEAN_SEL_GATE=1",
        ]
        .map(String::from)
        .to_vec();
        if live_portb {
            emit_env.push("AGRV2K_BRAM_PORTB_EXIT=1".into());
        }
        if live_direct_d {
            emit_env.push("AGRV2K_DIRECT_D=1".into());
        }
        for key in [
            "AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT",
            "AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT",
            "AGRV2K_DECODE_UNIQUE_GATE",
        ] {
            if set(env, key) {
                emit_env.push(format!("{key}=1"));
            }
        }
        for key in [
            "AGRV2K_ALIAS_REPAIR",
            "AGRV2K_OWNERSHIP_GATE",
            "AGRV2K_DISTANCE_GATE",
            "AGRV2K_ADJACENT_ROW_GATE",
        ] {
            if is1(key) {
                emit_env.push(format!("{key}=1"));
            }
        }
        if let Some(v) = env
            .get("AGRV2K_DUAL_LUT_CONST_BEL")
            .filter(|v| !v.is_empty())
        {
            emit_env.push(format!("AGRV2K_DUAL_LUT_CONST_BEL={v}"));
        }
        if pcf.is_some() {
            emit_env.extend(
                [
                    "AGRV2K_PHYSICAL_IO=1",
                    "AGRV2K_PADFEED_TOP=1",
                    "AGRV2K_HARDEN_PADFEED=1",
                ]
                .map(String::from),
            );
        }
        // Extra BELs and edges change deterministic placement even when no
        // net uses them. Keep the existing graph for earlier PCFs. emit_env
        // participates in the cache key, unlike the individual PCF bindings.
        if let Some(pins) = pcf
            && crate::emit::device::uses_large_package_pads(&p.device)
        {
            let mut inputs = false;
            let mut enables = false;
            if let Some(cells) = fo.netlist.value["modules"]["top"]["cells"].as_object() {
                for cell in cells.values().filter(|c| c["type"] == "GENERIC_IOB") {
                    let bel = cell["attributes"]["NEXTPNR_BEL"].as_str().unwrap_or("");
                    inputs |= bel.contains("_IPAD") || bel.contains("_IOB");
                    enables |= bel.contains("_OEPAD") || bel.contains("_IOB");
                }
            }
            if inputs {
                emit_env.push("AGRV2K_PACKAGE_INPUTS=1".into());
            }
            if enables {
                emit_env.push("AGRV2K_PACKAGE_ENABLES=1".into());
            }
            let ring = crate::emit::device::ring_outputs(&p.device);
            if pins.values().any(|pin| ring.contains_key(pin)) {
                emit_env.push("AGRV2K_RING_OUTPUTS=1".into());
            }
        }
        let left_outputs =
            pcf.is_some() && !crate::emit::device::uses_large_package_pads(&p.device);
        if left_outputs {
            emit_env.push("AGRV2K_LEFT_PAD_OUT=1".into());
        }
        let devdb = match custom {
            Some(path) => std::path::absolute(path).unwrap_or_default(),
            None => match self.ensure_devdb(&name, env, &emit_env, native_enable, async_clear) {
                Ok(path) => path,
                Err(e) => return Err(self.fail(format!("device database {name}: {e:#}"))),
            },
        };
        if fo.gpio4_request {
            env.insert("AGRV2K_MCU_GPIO4_REQUEST_PATHS".into(), "1".into());
            let ban = "BufMUX10@11,5->InputMUX11@11,5";
            let bl = env
                .get("AGRV2K_EDGE_BLACKLIST")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            env.insert(
                "AGRV2K_EDGE_BLACKLIST".into(),
                if bl.is_empty() {
                    ban.into()
                } else {
                    format!("{bl} {ban}")
                },
            );
            self.print(
                "[build] GPIO4 request corridor auto-enabled (MCU_GPIO4_OUT_DATA1 present); router kept on the witnessed InputMUX10 entry (InputMUX11 banned)",
            );
        }
        if left_outputs {
            env.insert("AGRV2K_LEFT_PAD_OUT".into(), "1".into());
        }
        if let Err(e) = validate_devdb(&devdb) {
            return Err(self.fail(e));
        }
        let devdb_s = devdb.to_string_lossy().into_owned();
        env.insert("AGRV2K_SPECIAL_ROUTE_DEVDB".into(), devdb_s.clone());
        env.insert("AGRV2K_CONDPLACE".into(), "1".into());
        env.insert("AGRV2K_BRAM_HARDCONST".into(), "1".into());
        for (k, v) in [
            (
                "AGRV2K_TIMING_CAL",
                "RMUX=0.855,IMUX=0.66,LUT=0.69,OMUX=0.65",
            ),
            ("AGRV2K_TIMING_FAMILY_NS", "RMUX=0.33,IMUX=0.22,OMUX=0.035"),
            (
                "AGRV2K_LANE_NS",
                "IN=0.9,OUT=-0.6,MASTER_IN=-0.65,MASTER_OUT=-0.6",
            ),
            ("AGRV2K_MIN_INPUT_INDEG", "5"),
        ] {
            env.entry(k.into()).or_insert_with(|| v.into());
        }
        for k in [
            "AGRV2K_BRAM_PINPACK",
            "AGRV2K_IO_PINPACK",
            "AGRV2K_CLUSTER_MEM_ACK",
            "AGRV2K_CLUSTER_RF_READY",
        ] {
            env.insert(k.into(), "1".into());
        }
        let seed_locked = env.contains_key("AGRV2K_CONDPLACE_SEED");
        env.entry("AGRV2K_CONDPLACE_SEED".into())
            .or_insert_with(|| "4".into());
        let route_seeds: Vec<String> = if seed_locked {
            vec![env["AGRV2K_CONDPLACE_SEED"].clone()]
        } else {
            vec!["4".into(), "2".into(), "7".into()]
        };
        // The shared graph contains the CLKIN BEL, but a pad-free image does
        // not request LED-pad emission. Keep explicit electrical requests subject to policy.
        if !crate::emit::device::uses_large_package_pads(&p.device) {
            env.insert("AGRV2K_LEDPADS".into(), "1".into());
        }
        env.insert("AGRV2K_CLEAN_SEL_GATE".into(), "1".into());
        let top = if fo.netlist.value["modules"].get("top").is_some() && p.top.is_some() {
            Some("top".to_string())
        } else {
            p.top.clone()
        };

        // Dense designs near the Q32 slice limit need local routing space.
        // Keep the established path for smaller designs and explicit research settings.
        let dense_partition = p.device == "AGRV2KQ32"
            && native_enable
            && env.get("AGRV2K_ABC9_AREA").map(String::as_str) == Some("1")
            && partition::near_capacity(&fo.netlist.value);
        if dense_partition {
            let changed = partition::reorder(&mut fo.netlist.value);
            std::fs::write(
                &fo.path,
                pyjson::dumps(&fo.netlist.value, pyjson::Style::Default),
            )
            .map_err(|e| self.fail(format!("cannot write partitioned netlist: {e}")))?;
            env.entry("AGRV2K_SHARED_CONTROL_CHUNK".into())
                .or_insert_with(|| "12".into());
            env.entry("AGRV2K_HEAP_SCARCITY".into())
                .or_insert_with(|| "1".into());
            self.print(format!("[build] near-capacity dense placement: connectivity partitioned {changed} register entries, twelve-register enable groups and scarce-cluster priority"));
        }

        Ok(Device {
            synthesized,
            devdb,
            top,
            route_seeds,
            dense_partition,
        })
    }
}
