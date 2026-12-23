//! Explicit configuration composition. Tables merge; scalars and arrays replace.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use toml::Value;

pub fn merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Table(base), Value::Table(overlay)) => {
            for (key, value) in overlay {
                if let Some(old) = base.get_mut(&key) {
                    merge(old, value);
                } else {
                    base.insert(key, value);
                }
            }
        }
        (base, overlay) => *base = overlay,
    }
}
fn parents(value: &mut Value) -> Result<Vec<String>> {
    let table = value
        .as_table_mut()
        .context("configuration must be a table")?;
    match table.remove("extends") {
        None => Ok(vec![]),
        Some(Value::String(p)) => Ok(vec![p]),
        Some(Value::Array(a)) => a
            .into_iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .context("extends must contain strings")
            })
            .collect(),
        _ => bail!("extends must be a string or an array of strings"),
    }
}
fn remove(base: &mut Value, child: &mut Value) -> Result<()> {
    if let Some(paths) = child.as_table_mut().unwrap().remove("remove") {
        for path in paths
            .as_array()
            .context("remove must be an array of dotted paths")?
        {
            let path = path.as_str().context("remove paths must be strings")?;
            // Parse TOML's dotted-key syntax, including quoted library names
            // such as libraries."foo.bar". Do not split quoted dots.
            let parsed: Value = toml::from_str(&format!("{path} = true"))?;
            fn keys(value: &Value, out: &mut Vec<String>) -> Result<()> {
                if value.as_bool() == Some(true) {
                    return Ok(());
                }
                let table = value.as_table().context("remove expects a dotted key")?;
                ensure!(table.len() == 1, "remove expects one dotted key");
                let (key, value) = table.iter().next().unwrap();
                out.push(key.clone());
                keys(value, out)
            }
            let mut parts = Vec::new();
            keys(&parsed, &mut parts)?;
            let mut keys = parts.iter().map(String::as_str).peekable();
            let mut node = &mut *base;
            while let Some(key) = keys.next() {
                let table = node
                    .as_table_mut()
                    .with_context(|| format!("cannot remove {path}"))?;
                if keys.peek().is_none() {
                    ensure!(
                        table.remove(key).is_some(),
                        "remove path does not exist: {path}"
                    );
                    break;
                }
                node = table
                    .get_mut(key)
                    .with_context(|| format!("remove path does not exist: {path}"))?;
            }
        }
    }
    Ok(())
}
pub fn project(text: &str) -> Result<Value> {
    fn merge_environment(base: &mut Value, overlay: Value) {
        // A library's source record is one selection. Replacing a registry
        // source with a path must not retain its inherited version or URL.
        if let Some(libraries) = overlay.get("libraries").and_then(Value::as_table)
            && let Some(existing) = base.get_mut("libraries").and_then(Value::as_table_mut)
        {
            for name in libraries.keys() {
                existing.remove(name);
            }
        }
        merge(base, overlay);
    }
    let mut value: Value = toml::from_str(text)?;
    let Some(environments) = value.get("env").and_then(Value::as_table).cloned() else {
        return Ok(value);
    };
    fn expand(
        name: &str,
        envs: &toml::Table,
        stack: &mut Vec<String>,
        cache: &mut BTreeMap<String, Value>,
    ) -> Result<Value> {
        if let Some(v) = cache.get(name) {
            return Ok(v.clone());
        }
        ensure!(
            stack.len() < 32 && !stack.iter().any(|n| n == name),
            "environment inheritance cycle or depth limit: {stack:?} -> {name}"
        );
        let mut own = envs
            .get(name)
            .with_context(|| format!("unknown inherited environment {name}"))?
            .clone();
        stack.push(name.into());
        let mut result = Value::Table(Default::default());
        for parent in parents(&mut own)? {
            merge_environment(&mut result, expand(&parent, envs, stack, cache)?);
        }
        remove(&mut result, &mut own)?;
        merge_environment(&mut result, own);
        stack.pop();
        cache.insert(name.into(), result.clone());
        Ok(result)
    }
    let mut output = toml::Table::new();
    let mut cache = BTreeMap::new();
    for name in environments.keys() {
        output.insert(
            name.clone(),
            expand(name, &environments, &mut vec![], &mut cache)?,
        );
    }
    value
        .as_table_mut()
        .unwrap()
        .insert("env".into(), Value::Table(output));
    Ok(value)
}
pub fn board(selection: &str, root: &Path) -> Result<(Value, Vec<PathBuf>)> {
    fn load(
        selection: &str,
        root: &Path,
        stack: &mut Vec<String>,
        files: &mut Vec<PathBuf>,
    ) -> Result<Value> {
        let (id, parent, text) =
            if let Some(board) = crate::BOARDS.iter().find(|b| b.id == selection) {
                (
                    selection.into(),
                    root.to_owned(),
                    board.definition.to_owned(),
                )
            } else {
                let path = root
                    .join(selection)
                    .canonicalize()
                    .with_context(|| format!("reading board {selection}"))?;
                files.push(path.clone());
                (
                    path.to_string_lossy().into_owned(),
                    path.parent().unwrap().to_owned(),
                    fs::read_to_string(path)?,
                )
            };
        ensure!(
            stack.len() < 32 && !stack.contains(&id),
            "board inheritance cycle or depth limit: {stack:?} -> {id}"
        );
        stack.push(id);
        let mut own: Value = toml::from_str(&text)?;
        let mut result = Value::Table(Default::default());
        for base in parents(&mut own)? {
            merge(&mut result, load(&base, &parent, stack, files)?);
        }
        remove(&mut result, &mut own)?;
        merge(&mut result, own);
        stack.pop();
        Ok(result)
    }
    let mut files = vec![];
    let value = load(selection, root, &mut vec![], &mut files)?;
    files.sort();
    files.dedup();
    Ok((value, files))
}

/// Inline INCLUDE files before hashing and generating the linker script.
/// Each INCLUDE must occupy a line, with a quoted or unquoted relative path.
pub fn linker(path: &Path) -> Result<(String, Vec<PathBuf>)> {
    fn expand(path: &Path, stack: &mut Vec<PathBuf>, files: &mut Vec<PathBuf>) -> Result<String> {
        let path = path.canonicalize()?;
        ensure!(
            stack.len() < 32 && !stack.contains(&path),
            "linker INCLUDE cycle or depth limit"
        );
        stack.push(path.clone());
        files.push(path.clone());
        let text = fs::read_to_string(&path)?;
        let mut out = String::new();
        for line in text.lines() {
            let line_trim = line.trim();
            if let Some(name) = line_trim.strip_prefix("INCLUDE")
                && name.starts_with(char::is_whitespace)
            {
                let name = name.trim();
                let name = if name.starts_with('"') {
                    name.strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .filter(|s| !s.contains('"'))
                        .context("quoted linker INCLUDE must occupy a whole line")?
                } else {
                    ensure!(
                        !name.chars().any(char::is_whitespace),
                        "linker INCLUDE must occupy a whole line"
                    );
                    name
                };
                ensure!(!name.is_empty(), "empty linker INCLUDE");
                out.push_str(&expand(&path.parent().unwrap().join(name), stack, files)?);
            } else {
                ensure!(
                    !line
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|word| word == "INCLUDE"),
                    "linker INCLUDE must occupy a whole line, outside comments"
                );
                out.push_str(line);
                out.push('\n');
            }
        }
        stack.pop();
        Ok(out)
    }
    let mut files = vec![];
    let text = expand(path, &mut vec![], &mut files)?;
    files.sort();
    files.dedup();
    Ok((text, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn environment_merge_order_arrays_and_removal() {
        let v = project(
            r#"schema=1
[env.base]
board="guition-jc4827q343"
features=["a"]
[env.base.memory]
stack_size=4096
heap_size=128
[env.other.memory]
stack_size=8192
[env.child]
extends=["base","other"]
remove=["features"]
[env.child.memory]
heap_size=256
"#,
        )
        .unwrap();
        let child = &v["env"]["child"];
        assert_eq!(child["memory"]["stack_size"].as_integer(), Some(8192));
        assert_eq!(child["memory"]["heap_size"].as_integer(), Some(256));
        assert!(child.get("features").is_none());
        for text in [
            "[env.a]\nextends='a'",
            "[env.a]\nextends='missing'",
            "[env.a]\nremove=['missing']",
            "[env.a]\nextends='b'\n[env.b]\nextends='a'",
        ] {
            assert!(project(text).is_err());
        }
    }
    #[test]
    fn file_inheritance_and_linker_dependencies() {
        let root = std::env::temp_dir().join(format!("weirdo-compose-{}", std::process::id()));
        fs::create_dir_all(root.join("child")).unwrap();
        fs::write(root.join("base.toml"), crate::Q343).unwrap();
        fs::write(
            root.join("child/custom.toml"),
            "extends='../base.toml'\nremove=['touch']\nid='custom'\n[console]\nbaud=57600\n",
        )
        .unwrap();
        let (v, files) = board("child/custom.toml", &root).unwrap();
        let b: crate::Board = v.try_into().unwrap();
        b.validate().unwrap();
        assert_eq!(files.len(), 2);
        assert!(b.touch.is_none());
        assert_eq!(b.console.baud, 57600);
        fs::write(root.join("a.x"), "INCLUDE \"child/b.x\"\nSECTIONS {}\n").unwrap();
        fs::write(root.join("child/b.x"), "MEMORY {}\n").unwrap();
        let (text, files) = linker(&root.join("a.x")).unwrap();
        assert_eq!(text, "MEMORY {}\nSECTIONS {}\n");
        assert_eq!(files.len(), 2);
        fs::write(root.join("a.x"), "INCLUDE\t\"child/b.x\"\n").unwrap();
        assert_eq!(linker(&root.join("a.x")).unwrap().0, "MEMORY {}\n");
        for bad in [
            "SECTIONS { INCLUDE child/b.x }",
            "INCLUDE child/b.x SECTIONS {}",
            "INCLUDE \"child/b.x\" SECTIONS {}",
        ] {
            fs::write(root.join("a.x"), bad).unwrap();
            assert!(linker(&root.join("a.x")).is_err());
        }
        fs::write(root.join("a.x"), "INCLUDE child/b.x\n").unwrap();
        fs::write(root.join("child/b.x"), "INCLUDE ../a.x\n").unwrap();
        assert!(linker(&root.join("a.x")).is_err());
        fs::write(root.join("base.toml"), "extends='child/custom.toml'").unwrap();
        assert!(board("base.toml", &root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
