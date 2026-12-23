//! Shared by native monitors and Weirdo, even when their tool stores differ.
// A loader can lose its serial path and serial number during reset. Serialize
// the whole family so two sessions cannot claim the same returning loader.
use anyhow::{Context, Result};
use std::fs::{self, File};

pub fn acquire(family: &str) -> Result<File> {
    let dir = std::env::home_dir()
        .context("Cannot locate user home for USB locks")?
        .join(".weirdo/device-locks");
    fs::create_dir_all(&dir)?;
    lock(&dir.join(family))
}
fn lock(path: &std::path::Path) -> Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    f.try_lock().context(
        "Device busy. Close the other Weirdo monitor or wait for its transfer to finish.",
    )?;
    Ok(f)
}
#[test]
fn exclusive_until_drop() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path().join("device");
    let first = lock(&p).unwrap();
    assert!(lock(&p).is_err());
    drop(first);
    assert!(lock(&p).is_ok());
}
