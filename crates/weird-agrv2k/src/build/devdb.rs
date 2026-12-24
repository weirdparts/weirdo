//! Cached device databases and shared leases held by each build.
use super::{Builder, Env0, Options};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The running engine's release and executable digest, so a database
/// emitted by other code is never reused.
fn emitter_identity() -> &'static str {
    static IDENTITY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    IDENTITY.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let digest = std::env::current_exe()
            .and_then(std::fs::read)
            .map(|bytes| {
                Sha256::digest(bytes)
                    .iter()
                    .take(8)
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            })
            .unwrap_or_default();
        format!("{}-{digest}", crate::VERSION)
    })
}

impl Builder<'_> {
    /// The device database for `name` and this option set, emitted into the
    /// cache (`BuildRequest::devdb_root`) the first time it is needed. Parallel
    /// builds wait on a lock while one of them emits.
    pub(super) fn ensure_devdb(
        &mut self,
        name: &str,
        env: &Env0,
        emit_env: &[String],
        native_enable: bool,
        async_clear: bool,
    ) -> Result<PathBuf> {
        let req = self.req;
        let engine = req.data_dir.join("engine");
        let chipdb = req.data_dir.join("chipdb");
        let mut context = crate::emit::meta::emit_context(
            emit_env,
            &env.iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<Vec<_>>(),
            native_enable,
            async_clear,
            &chipdb,
        )?;
        context.push(format!("WEIRD_AGRV2K_EMITTER={}", emitter_identity()));
        let fingerprint = crate::emit::meta::fingerprint(&engine, &chipdb, &context)?;
        let root = match &req.devdb_root {
            Some(root) => root.clone(),
            None => default_devdb_cache()?,
        };
        let devdb = std::path::absolute(root.join(format!("{name}-{}", &fingerprint[..16])))?;
        std::fs::create_dir_all(&root)?;
        let lease = acquire(&devdb, &fingerprint, |staging| {
            self.print(format!("[build] device database {name}: emitting"));
            let mut opts = Options::from_vars(env.iter().map(|(k, v)| (k.clone(), v.clone())));
            opts.set("AGRV2K_DATA", chipdb.to_string_lossy().into_owned());
            for kv in emit_env {
                if let Some((k, v)) = kv.split_once('=') {
                    opts.set(k, v);
                }
            }
            crate::emit::emit(opts, &req.data_dir, staging)?;
            crate::emit::meta::write_manifest(staging, &engine, &chipdb, &context)?;
            Ok(())
        })?;
        self.devdb_leases.push(lease);
        Ok(devdb)
    }
}

fn valid(path: &Path, fingerprint: &str) -> bool {
    std::fs::read_to_string(path.join(".source_sha256"))
        .is_ok_and(|s| s == format!("{fingerprint}\n"))
        && validate_devdb(path).is_ok()
}

/// Serialize publication separately from the shared lifetime of a database.
/// The OS releases both locks on process exit, even after a killed emitter.
fn acquire(
    path: &Path,
    fingerprint: &str,
    emit: impl FnOnce(&Path) -> Result<()>,
) -> Result<std::fs::File> {
    let publisher = lock_file(&path.with_extension("publish-lock"))?;
    // A browser build is alone with its files, which have no locks.
    if cfg!(target_family = "wasm") {
        if !valid(path, fingerprint) {
            emit(path)?;
            anyhow::ensure!(valid(path, fingerprint), "incomplete device database");
        }
        return Ok(publisher);
    }
    publisher.lock()?;
    let lease = devdb_lock(path)?;
    lease.lock_shared()?;
    if valid(path, fingerprint) {
        if let Ok(stamp) = std::fs::File::options()
            .append(true)
            .open(path.join(".source_sha256"))
        {
            let _ = stamp.set_modified(std::time::SystemTime::now());
        }
        return Ok(lease);
    }

    // Never replace an invalid view under a live reader. No other publisher
    // can acquire a new reader lease while we are repairing this view.
    if path.try_exists()? {
        lease.unlock()?;
        lease
            .try_lock()
            .context("invalid device database still in use")?;
        if path.try_exists()? {
            std::fs::remove_dir_all(path)?;
        }
        lease.unlock()?;
        lease.lock_shared()?;
    }
    let staging = path.with_extension("emitting");
    if staging.try_exists()? {
        std::fs::remove_dir_all(&staging)?;
    }
    emit(&staging)?;
    anyhow::ensure!(
        valid(&staging, fingerprint),
        "incomplete device database or inputs changed during emission"
    );
    std::fs::rename(&staging, path)?;
    if let Some(root) = path.parent() {
        prune_devdb_cache(root, path);
    }
    Ok(lease)
}

/// The lock lives beside the view so removing a view never replaces its inode.
fn devdb_lock(devdb: &Path) -> Result<std::fs::File> {
    lock_file(&devdb.with_extension("use-lock"))
}

fn lock_file(path: &Path) -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("opening database lease {}", path.display()))
}

/// Keep eight recent databases plus any still used by builds. `keep` is never
/// removed; an active older view is pruned by a later build after its lease ends.
fn prune_devdb_cache(root: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut dbs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.extension().is_none() && p != keep)
        .filter_map(|p| {
            Some((
                std::fs::metadata(p.join(".source_sha256"))
                    .ok()?
                    .modified()
                    .ok()?,
                p,
            ))
        })
        .collect();
    dbs.sort_by_key(|d| std::cmp::Reverse(d.0));
    for (_, path) in dbs.into_iter().skip(7) {
        let Ok(lease) = devdb_lock(&path) else {
            continue;
        };
        if lease.try_lock().is_err() {
            continue;
        }
        let _ = std::fs::remove_dir_all(path);
    }
}

/// `$XDG_CACHE_HOME/weird-agrv2k/devdb`, else `~/.cache/weird-agrv2k/devdb`.
fn default_devdb_cache() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".cache"),
    };
    Ok(base.join("weird-agrv2k").join("devdb"))
}

/// `_validate_uarch_devdb`; the special-route and clock bindings of the
/// database are checked again by the uarch when it loads it.
pub fn validate_devdb(devdb: &Path) -> std::result::Result<(), String> {
    if !devdb.join("dev_pips.csv").is_file() {
        return Err(format!(
            "device database {} is not present",
            devdb.display()
        ));
    }
    let required = [
        "dev_meta.csv",
        "dev_wires.csv",
        "dev_bels.csv",
        "dev_belpins.csv",
        "dev_pips.csv",
    ];
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|n| !devdb.join(n).is_file())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "uarch device database is incomplete: missing {}",
            missing.join(", ")
        ));
    }
    let bels = std::fs::read_to_string(devdb.join("dev_bels.csv")).map_err(|e| e.to_string())?;
    if !bels.lines().skip(1).any(|l| l.starts_with("CLKIN,")) {
        return Err("uarch device database has no CLKIN bel (emit with AGRV2K_LEDPADS=1)".into());
    }
    Ok(())
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    use std::time::Duration;
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn temp() -> Temp {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            Temp(std::env::temp_dir().join(format!("agrv2k-cache-{}-{now}", std::process::id())));
        std::fs::create_dir_all(&root.0).unwrap();
        root
    }

    fn emit(path: &Path) -> Result<()> {
        std::fs::create_dir(path)?;
        for name in [
            "dev_meta",
            "dev_pips",
            "dev_bels",
            "dev_belpins",
            "dev_wires",
        ] {
            std::fs::write(path.join(format!("{name}.csv")), "type,id\nCLKIN,0\n")?;
        }
        std::fs::write(path.join(".source_sha256"), "full-hash\n")?;
        Ok(())
    }

    #[test]
    fn damaged_views_and_interrupted_publication_are_recoverable() -> Result<()> {
        let root = temp();
        let db = root.0.join("view");
        std::fs::create_dir(db.with_extension("emit-lock"))?;
        assert!(
            acquire(&db, "full-hash", |p| {
                emit(p)?;
                anyhow::bail!("interrupted")
            })
            .is_err()
        );
        assert!(!db.exists());
        let lease = acquire(&db, "full-hash", emit)?;
        std::fs::write(db.join(".source_sha256"), "wrong\n")?;
        assert!(acquire(&db, "full-hash", emit).is_err());
        drop(lease);
        acquire(&db, "full-hash", emit)?;
        assert!(valid(&db, "full-hash"));
        std::fs::remove_file(db.join("dev_pips.csv"))?;
        acquire(&db, "full-hash", emit)?;
        assert!(valid(&db, "full-hash"));
        assert!(acquire(&db, "different", emit).is_err());
        assert!(!db.exists());
        Ok(())
    }

    #[test]
    fn concurrent_readers_publish_once() {
        let root = temp();
        let db = root.0.join("view");
        let calls = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    acquire(&db, "full-hash", |path| {
                        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        emit(path)
                    })
                    .unwrap()
                });
            }
        });
        assert_eq!(calls.into_inner(), 1);
    }

    #[test]
    fn pruning_waits_for_every_active_database_reader() {
        let root = temp();
        for n in 0..10 {
            let path = root.0.join(format!("view{n}"));
            std::fs::create_dir_all(&path).unwrap();
            let stamp = std::fs::File::create(path.join(".source_sha256")).unwrap();
            stamp
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(n))
                .unwrap();
        }
        let active = root.0.join("view0");
        let keep = root.0.join("view9");
        let first = devdb_lock(&active).unwrap();
        let second = devdb_lock(&active).unwrap();
        first.lock_shared().unwrap();
        second.lock_shared().unwrap();
        prune_devdb_cache(&root.0, &keep);
        assert!(active.is_dir());
        assert!(!root.0.join("view1").exists());
        drop(first);
        prune_devdb_cache(&root.0, &keep);
        assert!(active.is_dir());
        drop(second);
        prune_devdb_cache(&root.0, &keep);
        assert!(!active.exists());
        assert!(keep.is_dir());
    }
}
