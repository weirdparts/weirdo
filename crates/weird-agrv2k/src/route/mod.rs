//! Routing: nextpnr's router2 and the router1 legality check it ends with.

mod check;
mod router2;
#[cfg(test)]
mod tests;

pub use check::{check_routed_design, router1_check};
pub use router2::{Router2Cfg, Router2Stats, router2};

use crate::collections::FxHasher;
use std::hash::BuildHasherDefault;

pub(crate) type FxMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<FxHasher>>;
pub(crate) type FxSet<K> = std::collections::HashSet<K, BuildHasherDefault<FxHasher>>;
