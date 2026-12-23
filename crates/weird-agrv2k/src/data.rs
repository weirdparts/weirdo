//! Read-only access to the data directory (`chipdb/` and `engine/`).

use crate::csv::Table;
use anyhow::{Context, Result};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub struct Data {
    /// The data directory.
    pub root: PathBuf,
    /// `chipdb_root`: `AGRV2K_DATA` when set, else `<root>/chipdb`.
    pub chipdb: PathBuf,
    /// The packaged `<root>/chipdb`, for modules that read their module-relative `DATA`.
    pub package_chipdb: PathBuf,
    /// `<root>/engine`, for tables shipped beside the engine modules.
    pub engine: PathBuf,
    tables: RefCell<HashMap<PathBuf, Rc<Table>>>,
    bytes: RefCell<HashMap<PathBuf, Rc<Vec<u8>>>>,
}

impl Data {
    pub fn new(root: impl Into<PathBuf>, chipdb_override: Option<&str>) -> Data {
        let root = root.into();
        let package_chipdb = root.join("chipdb");
        let chipdb = chipdb_override
            .map(PathBuf::from)
            .unwrap_or_else(|| package_chipdb.clone());
        Data {
            engine: root.join("engine"),
            root,
            chipdb,
            package_chipdb,
            tables: Default::default(),
            bytes: Default::default(),
        }
    }

    /// `chipdb_root / name`.
    pub fn chipdb_path(&self, name: &str) -> PathBuf {
        self.chipdb.join(name)
    }

    /// File contents, read once per build.
    pub fn bytes(&self, path: &Path) -> Result<Rc<Vec<u8>>> {
        if let Some(found) = self.bytes.borrow().get(path) {
            return Ok(found.clone());
        }
        let raw = Rc::new(
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
        );
        self.bytes
            .borrow_mut()
            .insert(path.to_path_buf(), raw.clone());
        Ok(raw)
    }

    pub fn text(&self, path: &Path) -> Result<String> {
        let raw = self.bytes(path)?;
        String::from_utf8(raw.to_vec()).with_context(|| format!("{} is not UTF-8", path.display()))
    }

    /// A CSV table, parsed once per build.
    pub fn table(&self, path: &Path) -> Result<Rc<Table>> {
        if let Some(found) = self.tables.borrow().get(path) {
            return Ok(found.clone());
        }
        let raw = self.bytes(path)?;
        let text = std::str::from_utf8(&raw)
            .with_context(|| format!("{} is not UTF-8", path.display()))?;
        let table = Rc::new(Table::parse(text));
        self.tables
            .borrow_mut()
            .insert(path.to_path_buf(), table.clone());
        Ok(table)
    }

    pub fn chipdb_table(&self, name: &str) -> Result<Rc<Table>> {
        self.table(&self.chipdb_path(name))
    }

    pub fn json(&self, path: &Path) -> Result<Value> {
        let raw = self.bytes(path)?;
        serde_json::from_slice(&raw).with_context(|| format!("invalid JSON in {}", path.display()))
    }
}
