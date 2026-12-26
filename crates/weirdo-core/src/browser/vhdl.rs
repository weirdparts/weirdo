//! The project's VHDL as the simulator in the browser takes it.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use weird_board_config::fabric::{Sources, is_source};

pub fn translate(files: BTreeMap<String, String>, bench: Option<&str>) -> Result<Value> {
    let read = |path: &str| files.get(path).cloned();
    let code = files.iter().filter(|(path, _)| is_source(path));
    let code = code.map(|(path, text)| (path.clone(), text.clone()));
    let mut sources = Sources::new(code.collect(), &read);
    let Some(bench) = bench else {
        let problems: Vec<Value> = sources
            .check()
            .into_iter()
            .map(|problem| {
                let mut found = json!({
                    "path": problem.path,
                    "line": problem.pos.line,
                    "column": problem.pos.col,
                    "message": problem.text,
                });
                if problem.warning {
                    found["severity"] = "warning".into();
                }
                found
            })
            .collect();
        return Ok(json!({"files": sources.translated(), "problems": problems}));
    };
    let main = sources.tested(bench)?;
    let order = match sources.order(&main) {
        Ok(order) => order,
        // Mistakes in the VHDL, which have their places.
        Err(error) if format!("{error}").contains(": error: ") => {
            let log: Vec<String> = format!("{error}").lines().map(str::to_owned).collect();
            return Ok(json!({"files": {}, "sources": [], "log": log}));
        }
        Err(error) => return Err(error),
    };
    let top = sources.top(&main);
    let top = top.with_context(|| format!("Add an entity to {main}."))?;
    let log = sources.warnings.clone();
    Ok(json!({"files": sources.translated(), "sources": order, "top": top, "log": log}))
}
