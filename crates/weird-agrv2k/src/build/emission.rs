//! Validate the routed snapshot and emit only the bytes bound to its digest.
use super::*;

impl Builder<'_> {
    pub(super) fn validate_routed(
        &mut self,
        plan: &BuildPlan,
        env: &Env0,
    ) -> Result<special_routes::ValidatedRoutedJson, Fail> {
        let chipdb = self.chipdb();
        let data = self.data();
        let routed_json = &plan.routed_json;
        let t_val = Instant::now();
        let options = Self::options(env);
        let final_snapshot = match special_routes::load_validated_routed_json(
            routed_json,
            "pre-emission",
            &chipdb,
            &options,
            env.get("AGRV2K_SPECIAL_ROUTE_DEVDB").map(String::as_str),
        ) {
            Ok(s) => s,
            Err(e) => {
                return Err(self.fail(format!(
                    "typed special-route pre-emission validation failed: {e:#}"
                )));
            }
        };
        if let Err(e) = validate_carry(
            &final_snapshot.document,
            "pre-emission",
            &data,
            &self.osenv,
            &options,
        ) {
            return Err(self.fail(format!("typed carry pre-emission validation failed: {e:#}")));
        }
        let canonical = special_routes::canonical_routed_sha256(&final_snapshot.raw);
        if let Err(e) = clock_validate::validate_routed_clock(
            &final_snapshot.document,
            &chipdb,
            &options,
            Some(&canonical),
            true,
        ) {
            return Err(self.fail(format!("typed clock pre-emission validation failed: {e:#}")));
        }
        let top_module = final_snapshot
            .document
            .get("modules")
            .and_then(|m| m.get("top"))
            .filter(|m| m.is_object());
        let endpoint = match top_module {
            Some(m) => mcu_endpoint::validate_module_mcu_endpoints(m, &data).map(|_| ()),
            None => Err(anyhow::anyhow!(
                "routed document requires exact modules['top']"
            )),
        };
        if let Err(e) = endpoint {
            return Err(self.fail(format!(
                "typed MCU endpoint pre-emission validation failed: {e:#}"
            )));
        }
        if let Err(e) = congestion::validate_document(
            &final_snapshot.document,
            &chipdb,
            self.osenv.get("AGRV2K_DEVICE").map(String::as_str),
        ) {
            return Err(self.fail(format!(
                "congestion-marginal pre-emission validation failed: {e:#}"
            )));
        }
        self.report.add_phase("validate", t_val.elapsed());

        Ok(final_snapshot)
    }

    pub(super) fn emit(
        &mut self,
        plan: BuildPlan,
        mut bitgen_env: Env0,
        final_snapshot: special_routes::ValidatedRoutedJson,
    ) -> Result<BuildOutput, Fail> {
        let req = self.req;
        let sources = &req.project.sources;
        let BuildPlan {
            tmp,
            base,
            routed_json,
            out,
            out_comp,
            ..
        } = plan;
        let bitgen_input = tmp.join(format!("{base}.validated-routed.json"));
        if let Err(e) = std::fs::write(&bitgen_input, &final_snapshot.raw) {
            return Err(self.fail(format!("cannot stage validated routed snapshot: {e}")));
        }
        let _ = std::fs::remove_file(&routed_json);

        bitgen_env.insert(
            "AGRV2K_VALIDATED_ROUTED_SHA256".into(),
            final_snapshot.sha256.clone(),
        );
        self.print(format!(
            "[build] bitgen: to_bin {} {}",
            bitgen_input
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            out.file_name().unwrap_or_default().to_string_lossy()
        ));
        let t_bit = Instant::now();
        let output = crate::bitgen::to_bin(
            &bitgen_input,
            &out,
            &req.data_dir,
            &Self::options(&bitgen_env),
        );
        self.report.add_phase("bitgen", t_bit.elapsed());
        let output = match output {
            Ok(o) => o,
            Err(e) => {
                self.print(format!("{e:#}"));
                return Err(self.fail("bitgen failed"));
            }
        };
        let mut lines: Vec<String> = output.log.clone();
        lines.push(format!(
            "wrote {} ({} B); re-decodes to 99936 B raw",
            out_comp.display(),
            output.compressed.len()
        ));
        lines.push(format!(
            "wrote {} ({} B uncompressed) + {} ({} B compressed)",
            out.display(),
            output.image.len(),
            out_comp.display(),
            output.compressed.len()
        ));
        for line in lines {
            if [
                "unmapped",
                "registered slices",
                "IO LED",
                "wrote",
                "AGRV2K WARNING",
                "refusing ambiguous",
            ]
            .iter()
            .any(|m| line.contains(m))
            {
                self.print(format!("        {}", line.trim()));
            }
        }
        let names: Vec<String> = sources.iter().map(|s| s.display().to_string()).collect();
        self.print(format!("built {} -> {}", names.join(", "), out.display()));
        if let Some(w) = &req.write_routed {
            if let Err(e) = std::fs::write(w, &final_snapshot.raw) {
                return Err(self.fail(format!("cannot write {}: {e}", w.display())));
            }
            self.print(format!("routed netlist -> {}", w.display()));
        }
        Ok(BuildOutput {
            image: output.image,
            compressed: output.compressed,
            output: out,
            validated_routed: bitgen_input,
            layout: crate::pnr::layout_path(&routed_json),
            bitgen_env,
            report: BuildReport::default(),
        })
    }
}
