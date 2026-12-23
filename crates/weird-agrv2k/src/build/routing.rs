//! Escalate placement and fanout attempts and choose synthesis restarts.
use super::*;

impl Builder<'_> {
    pub(super) fn route(
        &mut self,
        plan: &BuildPlan,
        st: &State,
        device: Device,
    ) -> Result<RouteResult, Fail> {
        let req = self.req;
        let p = &req.project;
        let BuildPlan {
            setup,
            base,
            tmp,
            synth_json,
            routed_json,
            ..
        } = plan;
        let requested_seed = plan.requested_seed;
        let attempt_timeout = plan.attempt_timeout;
        let require_timing_path = setup.require_timing_path;
        let Device {
            synthesized,
            devdb,
            top,
            route_seeds,
            dense_partition,
        } = device;
        let Synthesized {
            fo,
            mut env,
            state_after,
            native_enable,
            prefer_constrained,
            ..
        } = synthesized;
        let stages = &state_after.fallback_stages;
        let devdb_s = devdb.to_string_lossy().into_owned();
        let live_portb = fo.live_portb;
        let settings = RouteSettings {
            devdb,
            devdb_s: devdb_s.clone(),
            top,
            dense_partition,
        };
        let pristine_bytes = std::fs::read(&fo.path)
            .map_err(|e| self.fail(format!("cannot read {}: {e}", fo.path.display())))?;
        let pristine = fo.netlist.value;
        drop(fo.log);
        let heap_first = fo.heap_first;
        let logic_memory_lowered = fo.logic_memory_lowered;
        let mut attempts = ladder::uarch_attempts(
            req.cap,
            req.maxfo,
            live_portb,
            heap_first,
            logic_memory_lowered,
        );
        // Mixed directions need room for both domains around the RAMs.
        // Prefer constrained placements only for uniform PIN21 readers.
        if prefer_constrained {
            // PIN21 normally requests cap=0 (HeAP). The external reader
            // contends for the ingress tiles with an independently clocked writer.
            // Try constrained placements first and keep HeAP as fallback.
            attempts.sort_by_key(|&(cap, fanout)| !(cap > 0 && fanout == 0));
            self.print("[build] split18: trying constrained placement for PIN21 reader first");
        } else if logic_memory_lowered {
            self.print("[build] logic memory: fanout-buffered placement first");
        } else if heap_first && !live_portb {
            self.print("[build] placer: placer_heap first for MCU-boundary/dense design");
        }
        let chipdb = self.chipdb();
        let data = self.data();
        let attempts_dir = tmp.join("attempts");
        let _ = std::fs::create_dir_all(&attempts_dir);
        let mut records: Vec<AttemptRecord> = Vec::new();
        let mut success_log: Option<String> = None;
        let mut routed_but_timing_failed = false;
        let mut placement_timing_missed = false;
        let mut no_fmax_available = false;
        let mut ladder_futile = false;
        let mut native_enable_reports: Vec<PathBuf> = Vec::new();
        let mut attempt_no = 0usize;
        let mut pre_clock_document = Value::Null;
        let automatic_mcu_cones = !env.contains_key("AGRV2K_MCU_CONE_DEPTH");
        for (ai, &(cap, fo_limit)) in attempts.iter().enumerate() {
            let mut netlist = pristine.clone();
            if fo_limit > 0 {
                self.print(format!(
                    "[build] fanout-split(maxfo={fo_limit}): fanout_split {base}.json {fo_limit}"
                ));
                let r = match front::buffers::fanout_split(&mut netlist, fo_limit as usize) {
                    Ok(r) => r,
                    Err(e) => {
                        return Err(
                            self.fail(format!("fanout-split(maxfo={fo_limit}) failed: {e:#}"))
                        );
                    }
                };
                let text = if r.written {
                    pyjson::dumps(&netlist, pyjson::Style::Default)
                } else {
                    String::from_utf8_lossy(&pristine_bytes).into_owned()
                };
                std::fs::write(synth_json, text).map_err(|e| {
                    self.fail(format!("cannot write {}: {e}", synth_json.display()))
                })?;
            } else {
                std::fs::write(synth_json, &pristine_bytes).map_err(|e| {
                    self.fail(format!("cannot write {}: {e}", synth_json.display()))
                })?;
            }
            let generic_place = cap == 0;
            if generic_place {
                env.remove("AGRV2K_CONDPLACE");
                env.remove("AGRV2K_CONDPLACE_CAP");
            } else {
                env.insert("AGRV2K_CONDPLACE".into(), "1".into());
                env.insert("AGRV2K_CONDPLACE_CAP".into(), cap.to_string());
            }
            let seeds = ladder::placement_seeds(generic_place, &route_seeds, requested_seed);
            let variants = if generic_place && requested_seed.is_some() {
                if env.get("AGRV2K_ROUTING_FEEDBACK").map(String::as_str) == Some("0")
                    || env.get("AGRV2K_ROUTING_SPREAD").map(String::as_str) == Some("0")
                {
                    ladder::BASE_HEAP_VARIANTS
                } else {
                    ladder::HEAP_VARIANTS
                }
            } else {
                1
            };
            let runs: Vec<(String, u64)> = seeds
                .iter()
                .flat_map(|s| (0..variants).map(move |v| (s.clone(), v)))
                .collect();
            for (seed_index, (seed, variant)) in runs.iter().enumerate() {
                let variant = *variant;
                if variant >= 4 && !records.last().is_some_and(|r| r.status.stalled) {
                    break;
                }
                if variant > 0
                    && automatic_mcu_cones
                    && records.last().is_some_and(ladder::mcu_cones_overfull)
                {
                    let depth = env
                        .get("AGRV2K_MCU_CONE_DEPTH")
                        .and_then(|d| d.parse::<i64>().ok())
                        .unwrap_or(ladder::MCU_CONE_DEPTH);
                    if depth <= 1 {
                        break;
                    }
                    env.insert("AGRV2K_MCU_CONE_DEPTH".into(), (depth / 2).to_string());
                    self.print(format!(
                        "[build] HeAP cannot fit the processor-fed cones into their regions; narrowing them to depth {}",
                        depth / 2
                    ));
                } else if variant > 0
                    && !records
                        .last()
                        .is_some_and(ladder::another_placement_worthwhile)
                {
                    break;
                }
                if !env.contains_key("AGRV2K_CONGESTION_PENALTY_NS")
                    && records.iter().any(|r| r.outcome == Outcome::RoutedUnsafe)
                {
                    env.insert("AGRV2K_CONGESTION_PENALTY_NS".into(), "25".into());
                    self.print("[build] rejected congestion-marginal route; subsequent attempts use a 25 ns avoidance cost");
                }
                if !generic_place {
                    env.insert("AGRV2K_CONDPLACE_SEED".into(), seed.clone());
                }

                let (mut popts, cmd) =
                    self.attempt_options(plan, &env, &settings, generic_place, seed, variant);
                let native_report = native_enable.then(|| {
                    std::path::absolute(attempts_dir.join(format!(
                        "attempt_{:02}_cap{cap}_seed{seed}_fo{fo_limit}.native-enable.json",
                        attempt_no + 1
                    )))
                    .unwrap_or_default()
                });
                match &native_report {
                    Some(path) => {
                        env.insert(
                            "AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT".into(),
                            path.to_string_lossy().into_owned(),
                        );
                    }
                    None => {
                        env.remove("AGRV2K_NATIVE_ENABLE_INFEASIBLE_REPORT");
                    }
                }
                let options = Self::options(&env);
                let t_val = Instant::now();
                if let Err(e) = special_routes::load_validated_routed_json(
                    synth_json,
                    "pre-nextpnr",
                    &chipdb,
                    &options,
                    Some(&devdb_s),
                ) {
                    return Err(self.fail(format!(
                        "typed special-route pre-nextpnr validation failed: {e:#}"
                    )));
                }
                pre_clock_document = match std::fs::read(synth_json)
                    .map_err(anyhow::Error::from)
                    .and_then(|b| Ok(serde_json::from_slice::<Value>(&b)?))
                {
                    Ok(v) => v,
                    Err(e) => {
                        return Err(
                            self.fail(format!("typed clock pre-nextpnr validation failed: {e:#}"))
                        );
                    }
                };
                if let Err(e) = clock_validate::validate_routed_clock(
                    &pre_clock_document,
                    &chipdb,
                    &options,
                    None,
                    false,
                ) {
                    return Err(
                        self.fail(format!("typed clock pre-nextpnr validation failed: {e:#}"))
                    );
                }
                self.report.add_phase("validate", t_val.elapsed());
                let placement_label = if generic_place && variant > 0 {
                    format!("placer_heap, seed={seed}, variant {variant}")
                } else if generic_place {
                    format!("placer_heap, seed={seed}")
                } else {
                    format!("cap={cap}, seed={seed}")
                };
                let fo_label = if fo_limit == 0 {
                    "off".to_string()
                } else {
                    format!("maxfo={fo_limit}")
                };
                self.print(format!(
                    "[build] place&route ({placement_label}, fanout {fo_label}): {}",
                    cmd.join(" ")
                ));
                popts.deadline = Some(Instant::now() + Duration::from_secs_f64(attempt_timeout));
                let t_pnr = Instant::now();
                let _ = std::fs::remove_file(routed_json);
                let replay = std::env::var_os("AG32_FABRIC_REPLAY_DIR").map(|d| {
                    PathBuf::from(d).join(format!(
                        "seed{}-run{}-attempt{:02}",
                        requested_seed.unwrap_or(0),
                        self.run_index,
                        attempt_no + 1
                    ))
                });
                let mut attempt_env = env.clone();
                if generic_place
                    && env.get("AGRV2K_ROUTING_FEEDBACK").map(String::as_str) != Some("0")
                {
                    attempt_env.insert(
                        "AGRV2K_ROUTING_HEAT".into(),
                        tmp.join("route-heat.json").to_string_lossy().into_owned(),
                    );
                    if variant >= ladder::BASE_HEAP_VARIANTS {
                        attempt_env.insert("AGRV2K_ROUTING_SPREAD".into(), "1".into());
                        attempt_env
                            .entry("AGRV2K_TILE_COMPACT_TIMING".into())
                            .or_insert_with(|| "1".into());
                    }
                }
                if let Some(stem) = &replay
                    && let Err(error) = write_replay(stem, &cmd, &devdb_s, &attempt_env, synth_json)
                {
                    self.print(format!(
                        "[build] could not capture attempt replay: {error:#}"
                    ));
                }
                let run = run_attempt(&popts, Env::from_vars(attempt_env));
                let pnr_secs = t_pnr.elapsed();
                if let Some(stem) = &replay {
                    let mut text = run.log.clone();
                    for (phase, secs) in &run.report.phases {
                        text.push_str(&format!("phase {phase:>6}: {secs:8.2}s\n"));
                    }
                    let _ = std::fs::write(stem.with_extension("log"), text);
                }
                self.report.add_phase("pnr", pnr_secs);
                if self
                    .req
                    .cancel
                    .as_ref()
                    .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
                {
                    return Err(self.fail("cancelled".to_string()));
                }
                let mut rlog = run.log;
                if run.timed_out {
                    let message = format!(
                        "{} ({} seconds); attempt is incomplete",
                        ladder::TIME_LIMIT_MARKER,
                        py_g(attempt_timeout)
                    );
                    self.print(format!("[build] {message}"));
                    rlog.push('\n');
                    rlog.push_str(&message);
                    rlog.push('\n');
                }
                attempt_no += 1;
                if let Some(path) = &native_report
                    && path.is_file()
                {
                    native_enable_reports.push(path.clone());
                }
                let status = run.report.status;
                let mut outcome = if run.returncode == 134 {
                    Outcome::Aborted
                } else if status.failure == Some(FailureKind::Hardware) {
                    Outcome::Nonretryable
                } else if status.succeeded(run.returncode, require_timing_path) {
                    Outcome::Routed
                } else if status.routed || status.placement_miss {
                    Outcome::TimingFailed
                } else {
                    Outcome::NotRouted
                };
                let mut post_snapshot = None;
                if outcome == Outcome::Routed {
                    let t_val = Instant::now();
                    let snap = match special_routes::load_validated_routed_json(
                        routed_json,
                        "post-nextpnr",
                        &chipdb,
                        &options,
                        Some(&devdb_s),
                    ) {
                        Ok(s) => s,
                        Err(e) => {
                            return Err(self.fail(format!(
                                "typed special-route post-nextpnr validation failed: {e:#}"
                            )));
                        }
                    };
                    if let Err(e) = congestion::validate_document(
                        &snap.document,
                        &chipdb,
                        self.osenv.get("AGRV2K_DEVICE").map(String::as_str),
                    ) {
                        outcome = Outcome::RoutedUnsafe;
                        let diagnostic = format!("[build] rejecting unsafe route candidate: {e:#}");
                        self.print(diagnostic.clone());
                        rlog.push('\n');
                        rlog.push_str(&diagnostic);
                        rlog.push('\n');
                    }
                    self.report.add_phase("validate", t_val.elapsed());
                    post_snapshot = Some(snap);
                }
                let record = AttemptRecord {
                    index: attempt_no,
                    cap,
                    seed: seed.clone(),
                    fanout: fo_limit,
                    outcome,
                    status,
                    log: rlog.clone(),
                };
                ladder::write_attempt_log(&attempts_dir, &record);
                self.report.attempts.push(AttemptSummary {
                    stages: stages.clone(),
                    index: attempt_no,
                    cap,
                    seed: seed.clone(),
                    fanout: fo_limit,
                    outcome,
                    timed_out: run.timed_out,
                    seconds: pnr_secs.as_secs_f64(),
                    error: rlog
                        .lines()
                        .rev()
                        .find(|l| l.starts_with("ERROR:"))
                        .map(str::to_string),
                });
                records.push(record);
                let rc = run.returncode;
                if outcome != Outcome::Aborted
                    && rc != 0
                    && status.failure == Some(FailureKind::CarryGraph)
                {
                    if default_carry_fallback_allowed(p, st) {
                        self.print("[build] no carry footprint has all required graph ingress; resynthesizing once with LUT carry fallback");
                        self.print(format!(
                            "[build] carry feasibility evidence retained at {}",
                            tmp.display()
                        ));
                        return Ok(RouteResult::Restart(restart_with_lut_carry(
                            &state_after,
                            "lut_carry_graph_infeasible",
                        )));
                    }
                    self.print(tail(&rlog, 4000));
                    return Err(
                        self.fail("requested hard-carry mapping has no feasible graph footprint")
                    );
                }
                if outcome == Outcome::NotRouted
                    && rc != 0
                    && status.failure == Some(FailureKind::CarrySeed)
                    && default_carry_fallback_allowed(p, st)
                {
                    self.print("[build] dedicated-carry cluster cannot be seated in its qualified corridor (the carry seed found no legal placement); resynthesizing once with LUT carry fallback");
                    self.print(format!(
                        "[build] dedicated-carry diagnostics retained at {}",
                        tmp.display()
                    ));
                    return Ok(RouteResult::Restart(restart_with_lut_carry(
                        &state_after,
                        "lut_carry_seed_unplaceable",
                    )));
                }
                if outcome == Outcome::NotRouted
                    && rc != 0
                    && (status.failure == Some(FailureKind::NoBels)
                        || status.failure == Some(FailureKind::RegisterInput)
                        || (native_enable && status.failure == Some(FailureKind::EnableCluster)))
                {
                    let why = if status.failure == Some(FailureKind::NoBels) {
                        "a cell type has no BEL in this mapping"
                    } else if status.failure == Some(FailureKind::RegisterInput) {
                        "the packer rejects a register input shape of this mapping"
                    } else if status.unreachable_bram_pin {
                        "no admitted slice output reaches a dynamic BRAM pin from its qualified source slot (the strict graph has no witnessed path)"
                    } else {
                        "native clock-enable cluster has no legal same-tile slot assignment"
                    };
                    self.print(format!("[build] {why}; seeds, caps and fanout cannot change that -- ending the ladder after attempt {attempt_no}"));
                    ladder_futile = true;
                    break;
                }
                if outcome == Outcome::Aborted {
                    self.print(tail(&rlog, 4000));
                    return Err(self.fail(
                        "nextpnr aborted; placement/routing retries are unsafe for this failure",
                    ));
                }
                if outcome == Outcome::Nonretryable {
                    self.print(tail(&rlog, 4000));
                    return Err(self.fail("nextpnr rejected a deterministic hardware constraint; placement/routing retries cannot make this image safe"));
                }
                if outcome == Outcome::Routed {
                    let snap = post_snapshot
                        .as_ref()
                        .expect("routed attempt has a snapshot");
                    let t_val = Instant::now();
                    if let Err(e) =
                        validate_carry(&snap.document, "post-nextpnr", &data, &self.osenv, &options)
                    {
                        return Err(
                            self.fail(format!("typed carry post-nextpnr validation failed: {e:#}"))
                        );
                    }
                    let canonical = special_routes::canonical_routed_sha256(&snap.raw);
                    if let Err(e) = clock_validate::validate_routed_clock(
                        &snap.document,
                        &chipdb,
                        &options,
                        Some(&canonical),
                        true,
                    ) {
                        return Err(
                            self.fail(format!("typed clock post-nextpnr validation failed: {e:#}"))
                        );
                    }
                    self.report.add_phase("validate", t_val.elapsed());
                    success_log = Some(rlog);
                    break;
                }
                if outcome == Outcome::TimingFailed {
                    if status.routed {
                        routed_but_timing_failed = true;
                    } else {
                        placement_timing_missed = true;
                    }
                    no_fmax_available |= status.no_fmax;
                    if no_fmax_available && require_timing_path {
                        break;
                    }
                }
                if !ladder_futile && seed_index + 1 < runs.len() {
                    self.print(
                        "[build]   no safe route met the target; retrying deterministic seed",
                    );
                }
            }
            if success_log.is_some() || ladder_futile || (no_fmax_available && require_timing_path)
            {
                break;
            }
            if ai + 1 < attempts.len() {
                self.print("[build]   no safe route met the target; escalating");
            }
        }
        let _ = std::fs::remove_file(synth_json);
        let Some(log) = success_log else {
            return self.exhausted(
                plan,
                state_after,
                native_enable,
                Exhausted {
                    records,
                    native_enable_reports,
                    pre_clock_document,
                    no_fmax_available,
                    routed_but_timing_failed,
                    placement_timing_missed,
                },
            );
        };
        let mut path = false;
        for line in log.lines() {
            if line.contains("Critical path report") {
                path = true;
            }
            if line.contains("Max frequency")
                || line.contains("Source-specific timing:")
                || line.contains("MHz (PASS")
                || line.contains("MHz (FAIL")
                || line.contains("No Fmax available")
            {
                path = false;
                self.print(format!("[timing] {}", line.trim()));
            } else if path && !line.trim().is_empty() {
                self.print(format!("[timing] {}", line.trim_end()));
            }
        }

        Ok(RouteResult::Routed(env))
    }

    fn exhausted(
        &mut self,
        plan: &BuildPlan,
        state_after: State,
        native_enable: bool,
        failed: Exhausted,
    ) -> Result<RouteResult, Fail> {
        let Exhausted {
            records,
            native_enable_reports,
            pre_clock_document,
            no_fmax_available,
            routed_but_timing_failed,
            placement_timing_missed,
        } = failed;
        let p = &self.req.project;
        let BuildPlan { tmp, setup, .. } = plan;
        let freq = setup.freq;
        let require_timing_path = setup.require_timing_path;
        let attempts_dir = tmp.join("attempts");
        let _ = std::fs::remove_file(&plan.routed_json);
        if ladder::tile_compaction_fallback_allowed(setup.auto_tile_compaction, &records) {
            self.print("[build] compact placement/routing ladder exhausted; retrying without tile compaction");
            self.print(format!(
                "[build] compact diagnostics retained at {}",
                tmp.display()
            ));
            let mut next = state_after.clone();
            next.tile_compaction_disabled = true;
            next.fallback_stages.push("uncompacted".into());
            return Ok(RouteResult::Restart(next));
        }
        if native_enable {
            let summary = ladder::summarize(&records);
            let text = ladder::format_summary(summary.as_ref(), &records, Some(&attempts_dir));
            self.print(text.unwrap_or_else(|| "None".into()));
            let selective = match ladder::native_enable_infeasible_groups(&native_enable_reports) {
                Ok(g) => g,
                Err(e) => {
                    self.print(format!(
                        "[build] native clock-enable selective report rejected: {e:#}"
                    ));
                    None
                }
            };
            if ladder::native_enable_selective_fallback_allowed(
                native_enable,
                &pre_clock_document,
                &records,
                selective.as_deref(),
                &state_after.fallback_stages,
            ) {
                let mut excluded: BTreeSet<String> =
                    state_after.excluded_groups.iter().cloned().collect();
                excluded.extend(selective.unwrap_or_default());
                if state_after
                    .enable_snapshot
                    .as_ref()
                    .is_none_or(|s| !s.is_file())
                {
                    return Err(
                        self.fail("native-enable selective fallback has no pre-qin snapshot")
                    );
                }
                self.print(format!(
                        "[build] native clock-enable placement has explicit zero-assignment groups; retrying from the same synthesized snapshot with only {} group(s) lowered to data logic",
                        excluded.len()
                    ));
                self.print(format!(
                    "[build] native clock-enable diagnostics retained at {}",
                    tmp.display()
                ));
                let mut next = state_after.clone();
                next.excluded_groups = excluded.into_iter().collect();
                next.fallback_stages
                    .push("selective_data_logic_enable".into());
                return Ok(RouteResult::Restart(next));
            }
        }
        if ladder::native_enable_fallback_allowed(native_enable, &pre_clock_document, &records) {
            self.print("[build] native clock-enable placement ladder exhausted; resynthesizing once with register data-logic enables");
            self.print(format!(
                "[build] native clock-enable diagnostics retained at {}",
                tmp.display()
            ));
            let mut next = state_after.clone();
            next.no_native_clock_enable = true;
            next.fallback_stages.push("data_logic_enable".into());
            return Ok(RouteResult::Restart(next));
        }
        if default_carry_fallback_allowed(p, &state_after) {
            self.print("[build] dedicated-carry route ladder exhausted; resynthesizing once with LUT carry fallback");
            self.print(format!(
                "[build] dedicated-carry diagnostics retained at {}",
                tmp.display()
            ));
            return Ok(RouteResult::Restart(restart_with_lut_carry(
                &state_after,
                "lut_carry",
            )));
        }
        let summary = ladder::summarize(&records);
        let report_log = summary
            .as_ref()
            .and_then(|s| s.representative)
            .map(|i| &records[i])
            .or_else(|| records.last())
            .map_or("", |record| record.log.as_str());
        if !report_log.is_empty() {
            self.print(tail(report_log, 4000));
        }
        if let Some(text) = ladder::format_summary(summary.as_ref(), &records, Some(&attempts_dir))
        {
            self.print(text);
        }
        if no_fmax_available && require_timing_path {
            return Err(self.fail(
                "frequency target requested, but nextpnr found no interior clocked timing path",
            ));
        }
        if routed_but_timing_failed {
            return Err(self.fail(format!(
                "routing completed, but the {:.3} MHz timing target was not met",
                freq as f64
            )));
        }
        if placement_timing_missed {
            return Err(self.fail(format!(
                "every placement misses the {:.3} MHz timing target before routing",
                freq as f64
            )));
        }
        let msg = if summary.as_ref().is_some_and(|s| {
            !s.signature_counts.is_empty()
                && s.signature_counts
                    .iter()
                    .all(|(k, _)| k.kind == "PLACEMENT")
        }) {
            "placement failed in every cap/fanout attempt; no routing conclusion can be drawn"
        } else {
            "implementation did not complete after cap/fanout escalation; see the per-attempt failure stages and diagnostics above"
        };
        let f = self.fail(msg);
        self.print(
                "hint: the default admission routes only through edges with a silicon witness at their exact position. `--tiered` also admits encoding-certain but unwitnessed edges; it may route this design, but such images have read 0 Hz on the board (2026-09-18). See docs/ROUTING_ADMISSION.md.",
            );
        Err(f)
    }

    fn attempt_options(
        &self,
        plan: &BuildPlan,
        env: &Env0,
        settings: &RouteSettings,
        generic_place: bool,
        seed: &str,
        variant: u64,
    ) -> (PnrOptions, Vec<String>) {
        let BuildPlan {
            base,
            synth_json,
            routed_json,
            requested_seed,
            ..
        } = plan;
        let freq = plan.setup.freq;
        let RouteSettings {
            devdb,
            devdb_s,
            top,
            ..
        } = settings;
        let dense_partition = settings.dense_partition;
        let heap_beta = env
            .get("AGRV2K_PLACER_HEAP_BETA")
            .filter(|s| !s.is_empty())
            .cloned()
            .or_else(|| {
                (env.get("AGRV2K_CARRY_SEGMENTS").map(String::as_str) == Some("1"))
                    .then(|| "0.7".to_string())
            });
        let mut popts = PnrOptions {
            uarch_args: vec![("chipdb".into(), devdb_s.clone())],
            json: synth_json.clone(),
            write: Some(routed_json.clone()),
            top: top.clone(),
            freq_mhz: Some(freq as f64),
            router: Some("router2".into()),
            cancel: self.req.cancel.clone(),
            timing_allow_fail: env
                .get("AGRV2K_TIMING_ALLOW_FAIL")
                .is_some_and(|v| v == "1"),
            ..PnrOptions::default()
        };
        if dense_partition {
            popts
                .settings
                .push(("router2/stallIterations".into(), "1000".into()));
        }
        let mut cmd = vec![
            "agrv2k-pnr".to_string(),
            "--uarch".into(),
            "agrv2k".into(),
            "-o".into(),
            devdb
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            "--json".into(),
            format!("{base}.json"),
            "--write".into(),
            format!("{base}_routed.json"),
            "--router".into(),
            "router2".into(),
        ];
        if dense_partition {
            cmd.extend(["--set".into(), "router2/stallIterations=1000".into()]);
        }
        if let Some(t) = top {
            cmd.extend(["--top".into(), t.clone()]);
        }
        cmd.extend(["--freq".into(), freq.to_string()]);
        popts.place_timing_check = true;
        if generic_place {
            popts.placer = Some("heap".into());
            let random_variant = variant % ladder::BASE_HEAP_VARIANTS;
            popts.seed = seed.parse::<u64>().ok().map(|s| s + (random_variant << 32));
            cmd.extend([
                "--placer".into(),
                "heap".into(),
                "--seed".into(),
                popts
                    .seed
                    .map_or_else(|| seed.to_owned(), |s| s.to_string()),
            ]);
            let beta = if random_variant >= 4 {
                Some("0.5".to_string())
            } else if random_variant % 2 == 1 {
                let b: f32 = heap_beta
                    .as_deref()
                    .map_or(0.9, |b| b.parse().unwrap_or(0.9));
                Some(ladder::spread_beta(b).to_string())
            } else {
                heap_beta.clone()
            };
            if let Some(b) = &beta {
                popts.placer_heap_beta = b.parse().ok();
                cmd.extend(["--placer-heap-beta".into(), b.clone()]);
            }
        }
        if requested_seed.is_some() && !generic_place {
            popts.seed = seed.parse().ok();
            cmd.extend(["--seed".into(), seed.to_owned()]);
        }

        (popts, cmd)
    }
}

struct RouteSettings {
    devdb: PathBuf,
    devdb_s: String,
    top: Option<String>,
    dense_partition: bool,
}

struct Exhausted {
    records: Vec<AttemptRecord>,
    native_enable_reports: Vec<PathBuf>,
    pre_clock_document: Value,
    no_fmax_available: bool,
    routed_but_timing_failed: bool,
    placement_timing_missed: bool,
}
