//! Resolve drafts using desktop semantics, then check what the installed
//! browser pack can actually build. Never choose hardware from an edit.
use super::Request;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use weird_board_config::{Board, Environment, Framework, ProjectFile, resolve_snapshot};

const PROJECT: &str = "weird.toml";

fn selected(text: &str) -> Result<(String, Environment)> {
    ProjectFile::parse(text)?.select(None)
}

pub(super) fn inspect(req: &Request) -> Result<Value> {
    let (name, env) = selected(req.files.get(PROJECT).context("Missing weird.toml")?)?;
    let target = match env.board.as_str() {
        "boards/chiare.toml" => "chiare",
        "boards/diretta.toml" => "diretta",
        _ => bail!("Open a project with boards/chiare.toml or boards/diretta.toml."),
    };
    let runtime = match env.framework {
        Framework::Arduino => "arduino",
        Framework::Micropython => "micropython",
        Framework::Rust if env.runtime == "embassy" => "embassy",
        Framework::Rust => "rust",
    };
    Ok(json!({"target":target,"runtime":runtime,"environment":name}))
}

#[derive(Serialize)]
struct Diagnostic {
    path: String,
    line: usize,
    column: usize,
    message: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Report {
    diagnostics: Vec<Diagnostic>,
    environment: String,
    wrong_board: bool,
    rust_flash: bool,
}

fn diagnostic(path: &str, text: &str, offset: usize, message: String) -> Diagnostic {
    let before = &text[..text.floor_char_boundary(offset.min(text.len()))];
    let line = 1 + before.bytes().filter(|b| *b == b'\n').count();
    let column = 1 + before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count();
    Diagnostic {
        path: path.to_owned(),
        line,
        column,
        message,
    }
}

fn parse_error(path: &str, text: &str, error: anyhow::Error) -> Diagnostic {
    if let Some(e) = error.downcast_ref::<toml::de::Error>() {
        let offset = e.span().map_or_else(
            || {
                e.message()
                    .split('`')
                    .nth(1)
                    .and_then(|k| text.find(k))
                    .unwrap_or(0)
            },
            |s| s.start,
        );
        return diagnostic(path, text, offset, e.message().to_owned());
    }
    diagnostic(path, text, 0, format!("{error:#}"))
}

fn field(path: &str, text: &str, keys: &[&str], message: String) -> Diagnostic {
    let mut offset = 0;
    if let Ok(doc) = toml_edit::Document::parse(text) {
        let mut item = doc.as_item();
        for key in keys {
            let Some(child) = item.get(*key) else { break };
            item = child;
            if let Some(span) = item.span() {
                offset = span.start
            }
        }
    }
    diagnostic(path, text, offset, message)
}

// Compare normalized values. Return the specific differing keys for Monaco.
fn differences(a: &Value, b: &Value, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    if a == b || out.len() >= 32 {
        return;
    }
    if a.is_object() || b.is_object() {
        let empty = serde_json::Map::new();
        let left = a.as_object().unwrap_or(&empty);
        let right = b.as_object().unwrap_or(&empty);
        if left.is_empty() && right.is_empty() {
            out.push(prefix.clone());
            return;
        }
        for key in left
            .keys()
            .chain(right.keys().filter(|k| !left.contains_key(*k)))
        {
            prefix.push(key.clone());
            differences(&a[key], &b[key], prefix, out);
            prefix.pop();
        }
    } else {
        out.push(prefix.clone())
    }
}

fn check(req: &Request) -> Result<Report> {
    let manifest = req.files.get(PROJECT).context("Missing weird.toml")?;
    let (name, env) = match selected(manifest) {
        Ok(pair) => pair,
        Err(err) => {
            return Ok(Report {
                diagnostics: vec![parse_error(PROJECT, manifest, err)],
                ..Report::default()
            });
        }
    };
    let (_, mut base) = selected(&req.base)?;
    // Both USB layouts use the same bare Rust starter and USB-only fabric.
    // Resolve against the requested packaged layout, keeping every other
    // setting subject to the normal snapshot comparison.
    let rust_flash = req.target == "diretta"
        && base.framework == Framework::Rust
        && base.runtime == "none"
        && env.boot == weird_board_config::ag32::BOOT_USB;
    if rust_flash {
        base.boot.clone_from(&env.boot);
    }
    let path = base.board.as_str();
    let definition = match req.target.as_str() {
        "chiare" => weird_board_config::CHIARE,
        "diretta" => weird_board_config::DIRETTA,
        _ => bail!("Unsupported browser board"),
    };
    ensure!(
        path == format!("boards/{}.toml", req.target),
        "Mismatched SDK and board"
    );
    let text = req.files.get(path).context("Missing board file")?;
    let board: Board = match toml::from_str(text) {
        Ok(b) => b,
        Err(e) => {
            return Ok(Report {
                diagnostics: vec![parse_error(path, text, e.into())],
                environment: name,
                ..Report::default()
            });
        }
    };
    let expected = resolve_snapshot(&base, definition)?;
    let actual = resolve_snapshot(&env, text);
    let mut diagnostics = vec![];
    let expected_board = serde_json::to_value(&expected.board)?;
    let mut project_diff = vec![];
    // These fields are compiled into Resolved. Compare their effective
    // values below, including any board overrides and inferred boot mode.
    let settings = |env: &Environment| -> Result<Value> {
        let mut value = serde_json::to_value(env)?;
        let map = value.as_object_mut().context("Invalid environment")?;
        for field in [
            "libraries",
            "board_overrides",
            "boot",
            "memory",
            "flash",
            "fabric",
            "executor",
        ] {
            map.remove(field);
        }
        Ok(value)
    };
    let input = settings(&env)?;
    let reference = settings(&base)?;
    differences(&input, &reference, &mut vec![], &mut project_diff);
    if env.toolchain != base.toolchain {
        diagnostics.push(field(
            PROJECT,
            manifest,
            &["toolchain", "version"],
            format!(
                "The browser SDK requires toolchain {}.",
                base.toolchain.version
            ),
        ));
    }
    let mut board_diff = vec![];
    // Comparing typed results is the gate. Computing changed keys below
    // only explains that decision, even for fields omitted on serialization.
    let incompatible = input != reference || actual.as_ref().ok() != Some(&expected);
    let resolved_error = actual.as_ref().err().map(|e| format!("{e:#}"));
    match actual {
        Ok(resolved) => {
            let mut differences_out = vec![];
            differences(
                &serde_json::to_value(&resolved)?,
                &serde_json::to_value(&expected)?,
                &mut vec![],
                &mut differences_out,
            );
            for mut keys in differences_out {
                if keys.first().is_some_and(|k| k == "board") {
                    keys.remove(0);
                    board_diff.push(keys);
                } else {
                    project_diff.push(keys)
                }
            }
        }
        Err(_) => {
            differences(
                &serde_json::to_value(&board)?,
                &expected_board,
                &mut vec![],
                &mut board_diff,
            );
            let mut diff = vec![];
            differences(
                &serde_json::to_value(&env)?,
                &serde_json::to_value(&base)?,
                &mut vec![],
                &mut diff,
            );
            for keys in diff {
                if !project_diff.contains(&keys) && keys[0] != "libraries" {
                    project_diff.push(keys)
                }
            }
        }
    }
    for mut keys in board_diff {
        let mut overrides = env.board_overrides.as_ref().and_then(|t| t.get(&keys[0]));
        for k in &keys[1..] {
            overrides = overrides.and_then(|v| v.get(k))
        }
        if overrides.is_some() {
            keys.insert(0, "board_overrides".into());
            project_diff.push(keys);
        } else {
            let expected_value = keys.iter().fold(&expected_board, |value, key| &value[key]);
            let hint = if expected_value.is_null() {
                "Remove this setting or export for a desktop build.".to_string()
            } else {
                format!("Use {expected_value} or export for a desktop build.")
            };
            let message = format!(
                "{} differs from the {} browser SDK. {hint} {}",
                keys.join("."),
                req.target,
                resolved_error.as_deref().unwrap_or("")
            );
            diagnostics.push(field(
                path,
                text,
                &keys.iter().map(String::as_str).collect::<Vec<_>>(),
                message,
            ));
        }
    }
    for keys in project_diff {
        let mut parts = vec!["env", name.as_str()];
        parts.extend(keys.iter().map(String::as_str));
        let message = format!(
            "{} is incompatible with this browser SDK. {}",
            keys.join("."),
            resolved_error
                .as_deref()
                .unwrap_or("Restore this setting or export for a desktop build.")
        );
        diagnostics.push(field(PROJECT, manifest, &parts, message));
    }
    if diagnostics.is_empty() && incompatible {
        diagnostics.push(field(
            PROJECT,
            manifest,
            &["env", &name],
            resolved_error.unwrap_or_else(|| {
                "The resolved configuration requires a different browser SDK.".into()
            }),
        ));
    }
    Ok(Report {
        diagnostics,
        environment: name,
        rust_flash,
        wrong_board: board.id != expected.board.id || board.chip != expected.board.chip,
    })
}

pub(super) fn require(req: &Request) -> Result<()> {
    let report = check(req)?;
    if let Some(first) = report.diagnostics.first() {
        bail!(
            "{}:{}:{}: {}",
            first.path,
            first.line,
            first.column,
            first.message
        )
    }
    Ok(())
}

pub(super) fn validate(req: &Request) -> Result<Value> {
    let mut report = check(req)?;
    if report.diagnostics.is_empty()
        && !req.rust_project()?
        && let Err(error) = super::packages::plan(req, None)
    {
        report.diagnostics.push(field(
            PROJECT,
            &req.files[PROJECT],
            &["env", &report.environment, "libraries"],
            format!("{error:#}"),
        ));
    }
    Ok(serde_json::to_value(report)?)
}
