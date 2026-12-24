//! A cache entry is complete only after the engine succeeds and its image
//! passes the device-format checks. Return the bytes we verified to the probe.
use super::{DEVICE_ID, IMAGE_BYTES};
use crate::toolchain::{digest_bytes, replace};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Image {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

// The fabric uses CRC-32/BZIP2 over the header and payload. Flash readback
// independently uses IEEE CRC-32 over the entire file.
fn crc(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for &byte in bytes {
        value ^= u32::from(byte) << 24;
        for _ in 0..8 {
            value = (value << 1) ^ if value >> 31 != 0 { 0x04c1_1db7 } else { 0 };
        }
    }
    !value
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        bytes.len() == IMAGE_BYTES as usize,
        "expected a {IMAGE_BYTES}-byte fabric image"
    );
    ensure!(
        bytes[..4] == DEVICE_ID.to_be_bytes() && bytes[4..8] == 0xffffu32.to_be_bytes(),
        "invalid AG32 fabric header"
    );
    let (payload, checksum) = bytes.split_at(bytes.len() - 4);
    ensure!(
        crc(payload).to_be_bytes() == checksum,
        "AG32 fabric CRC mismatch"
    );
    Ok(bytes)
}

/// The key of a design and the directory for its image.
pub fn entry(
    output: &Path,
    engine: &str,
    verilog: &[(&str, &str)],
    pcf: &str,
    request: &Value,
) -> Result<(String, PathBuf)> {
    // Hash the exact settings sent to the compiler (including seed waves and
    // timeouts), before adding the location. Tuple encoding separates fields.
    let mut inputs = serde_json::to_vec(&(engine, verilog[0].1, pcf, request))?;
    for (_, text) in &verilog[1..] {
        inputs.extend(serde_json::to_vec(text)?);
    }
    let key = digest_bytes(&inputs);
    let dir = output.join(format!("fabric-{}", &key[..16]));
    Ok((key, dir))
}

fn record(key: &str, bytes: &[u8]) -> String {
    format!("{key} {}\n", digest_bytes(bytes))
}

/// The image in an entry's directory, if its build finished.
pub fn finished(key: &str, dir: &Path) -> Option<Image> {
    let path = dir.join("fabric.bin");
    let saved = fs::read_to_string(dir.join("complete.sha256")).ok()?;
    let bytes = read(&path).ok()?;
    (saved == record(key, &bytes)).then_some(Image { path, bytes })
}

pub fn build(
    output: &Path,
    engine: &str,
    verilog: &[(&str, &str)],
    pcf: &str,
    mut request: Value,
    run: impl FnOnce(&Path) -> Result<()>,
) -> Result<Image> {
    let (key, dir) = entry(output, engine, verilog, pcf, &request)?;
    fs::create_dir_all(&dir)?;
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("build.lock"))?;
    lock.lock()?;

    if let Some(image) = finished(&key, &dir) {
        return Ok(image);
    }
    let path = dir.join("fabric.bin");
    let stamp = dir.join("complete.sha256");

    // Failed builds and engines that exit successfully without writing an
    // image must never resurrect an earlier result.
    for file in [&stamp, &path] {
        if let Err(error) = fs::remove_file(file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
    }
    for (name, text) in verilog {
        fs::write(dir.join(name), text)?;
    }
    fs::write(dir.join("board.pcf"), pcf)?;
    request["directory"] = serde_json::json!(dir);
    let input = dir.join("request.json");
    fs::write(&input, serde_json::to_vec_pretty(&request)?)?;
    run(&input)?;
    let bytes = read(&path)?;
    replace(&stamp, record(&key, &bytes).as_bytes())?;
    Ok(Image { path, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn example(byte: u8) -> Vec<u8> {
        let mut data = vec![0x40, 0x20, 0, 1, 0, 0, 255, 255];
        data.resize(IMAGE_BYTES as usize - 4, byte);
        data.extend(crc(&data).to_be_bytes());
        data
    }

    #[test]
    fn validates_and_binds_images_to_successful_requests() -> Result<()> {
        assert_eq!(crc(b"123456789"), 0xfc89_1918);
        let tmp = tempfile::tempdir()?;
        let get = |hz, run: fn(&Path) -> Result<()>| {
            build(
                tmp.path(),
                "test",
                &[("top.v", "rtl")],
                "pins",
                json!({"pin_clock_hz": hz}),
                run,
            )
        };
        let write = |request: &Path| {
            fs::write(request.with_file_name("fabric.bin"), example(0))?;
            Ok(())
        };
        let image = get(1, write)?;
        let hit = |_: &Path| -> Result<()> { panic!("unexpected rebuild") };
        assert_eq!(get(1, hit)?.bytes, image.bytes);
        assert_ne!(get(2, write)?.path, image.path);
        let mut corrupt = image.bytes.clone();
        corrupt[1000] ^= 1;
        for bad in [corrupt, example(1), vec![0; 100]] {
            fs::write(&image.path, bad)?;
            assert_eq!(get(1, write)?.bytes, image.bytes);
        }
        let stamp = image.path.with_file_name("complete.sha256");
        fs::write(&stamp, "stale")?;
        assert!(
            get(1, |request| {
                fs::write(request.with_file_name("fabric.bin"), example(0))?;
                anyhow::bail!("failed after writing")
            })
            .is_err()
        );
        assert!(!stamp.exists());
        assert!(get(1, |_| Ok(())).is_err());
        assert!(
            get(1, |request| {
                fs::write(
                    request.with_file_name("fabric.bin"),
                    vec![0; IMAGE_BYTES as usize],
                )?;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(get(1, write)?.bytes, image.bytes);
        Ok(())
    }

    #[test]
    fn concurrent_requests_share_one_build() {
        let tmp = tempfile::tempdir().unwrap();
        let calls = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    build(
                        tmp.path(),
                        "test",
                        &[("top.v", "rtl")],
                        "pins",
                        json!({}),
                        |request| {
                            calls.fetch_add(1, Ordering::SeqCst);
                            fs::write(request.with_file_name("fabric.bin"), example(0))?;
                            Ok(())
                        },
                    )
                    .unwrap();
                });
            }
        });
        assert_eq!(calls.into_inner(), 1);
    }
}
