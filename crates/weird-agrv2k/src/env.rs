//! The environment a build runs with, nextpnr's `std::getenv`.
//!
//! Builds run in-process, so each context carries its own snapshot instead of
//! reading the process environment.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Memo = HashMap<&'static str, Arc<dyn Any + Send + Sync>>;

/// Environment variables plus values parsed from them once.
#[derive(Debug, Default)]
pub struct Env {
    vars: HashMap<String, String>,
    memo: Mutex<Memo>,
}

impl Clone for Env {
    fn clone(&self) -> Self {
        Env::from_vars(self.vars.clone())
    }
}

impl Env {
    /// The given variables.
    pub fn from_vars(vars: impl IntoIterator<Item = (String, String)>) -> Self {
        Env {
            vars: vars.into_iter().collect(),
            memo: Mutex::default(),
        }
    }

    /// A snapshot of this process's environment.
    pub fn from_process() -> Self {
        Env::from_vars(std::env::vars())
    }

    /// `std::getenv`: `None` when unset, `Some("")` when set empty.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    /// Whether `name` is set at all (`getenv(name) != nullptr`).
    pub fn is_set(&self, name: &str) -> bool {
        self.vars.contains_key(name)
    }

    /// The value cached under `key`, computing it with `init` on first use:
    /// the equivalent of a C++ function-local `static`. `init` runs without
    /// the cache locked; if two threads race, the first stored value wins.
    pub fn memo<T: Any + Send + Sync>(
        &self,
        key: &'static str,
        init: impl FnOnce() -> T,
    ) -> Arc<T> {
        if let Some(v) = self.memo.lock().unwrap().get(key) {
            return v
                .clone()
                .downcast()
                .expect("memo key reused with another type");
        }
        let value: Arc<dyn Any + Send + Sync> = Arc::new(init());
        let mut memo = self.memo.lock().unwrap();
        let v = memo.entry(key).or_insert(value).clone();
        v.downcast().expect("memo key reused with another type")
    }
}
