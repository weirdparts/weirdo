//! Exchange source snapshots with the browser. No Git metadata or build output.
use super::*;
use std::io::{Read, Seek};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
const LIMIT: u64 = 64 * 1024 * 1024;
fn portable(name: &str) -> bool {
    !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|part| {
            if part == ".gitignore" {
                return true;
            }
            if part.is_empty() || part.starts_with('.') || part.ends_with([' ', '.']) {
                return false;
            }
            let stem = part.split('.').next().unwrap().to_ascii_lowercase();
            !matches!(stem.as_str(), "aux" | "prn" | "con" | "nul")
                && !(stem.len() == 4
                    && (stem.starts_with("com") || stem.starts_with("lpt"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}
fn unpack(file: fs::File, root: &Path) -> Result<()> {
    ensure!(file.metadata()?.len() <= LIMIT, "Choose a ZIP under 64 MiB");
    let mut zip = ZipArchive::new(file)?;
    ensure!(zip.len() <= 8192, "Too many files in ZIP");
    let mut remaining = LIMIT;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        ensure!(
            !entry.is_symlink()
                && entry.enclosed_name().is_some()
                && (matches!(name.as_str(), ".gitignore" | ".cargo/config.toml")
                    || (portable(&name)
                        && (permitted(&name) || name.starts_with("vendor/weird-hal/")))),
            "Unsupported ZIP entry {name}. Choose a Weirdo project export."
        );
        let dest = root.join(&name);
        fs::create_dir_all(dest.parent().unwrap())?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest)?;
        let n = std::io::copy(&mut entry.take(remaining + 1), &mut out)?;
        remaining = remaining
            .checked_sub(n)
            .context("Expanded ZIP exceeds 64 MiB")?;
    }
    read(root)?;
    Ok(())
}
pub(super) fn import(app: &AppHandle) -> Result<PathBuf> {
    let zip = app
        .dialog()
        .file()
        .add_filter("Weirdo project", &["zip"])
        .blocking_pick_file()
        .context("No ZIP selected")?
        .into_path()
        .context("Select a local ZIP")?;
    let parent = app
        .dialog()
        .file()
        .set_title("Choose a parent folder for this project")
        .blocking_pick_folder()
        .context("No folder selected")?
        .into_path()
        .context("Choose a local folder")?;
    let name = zip
        .file_stem()
        .and_then(|v| v.to_str())
        .context("Invalid ZIP name")?;
    ensure_name(name)?;
    let dest = parent.join(name);
    ensure!(!dest.try_exists()?, "A folder named {name} already exists");
    let tmp = tempfile::tempdir_in(parent)?;
    unpack(fs::File::open(zip)?, tmp.path())?;
    fs::rename(tmp.path(), &dest)?;
    Ok(dest)
}
fn pack(out: impl Write + Seek, root: &Path, files: Files) -> Result<()> {
    let mut zip = ZipWriter::new(out);
    let options = SimpleFileOptions::default();
    for (name, text) in files {
        ensure!(
            permitted(&name) && portable(&name),
            "Unsupported file {name}"
        );
        zip.start_file(name, options)?;
        zip.write_all(text.as_bytes())?;
    }
    for name in [".gitignore", ".cargo/config.toml"] {
        let path = root.join(name);
        if path.is_file() {
            ensure!(
                !path.symlink_metadata()?.is_symlink()
                    && path.canonicalize()?.starts_with(root)
                    && path.metadata()?.len() <= 1024 * 1024,
                "Invalid configuration file"
            );
            zip.start_file(name, options)?;
            std::io::copy(&mut fs::File::open(path)?, &mut zip)?;
        }
    }
    // Keep the project's original SDK, including older project pins.
    let sdk = root.join("vendor/weird-hal");
    if sdk.try_exists()? {
        let mut todo = vec![sdk];
        let mut remaining = LIMIT;
        while let Some(path) = todo.pop() {
            ensure!(
                !path.symlink_metadata()?.is_symlink() && path.canonicalize()?.starts_with(root),
                "Link in SDK"
            );
            if path.is_dir() {
                for entry in fs::read_dir(path)? {
                    let p = entry?.path();
                    if !matches!(
                        p.file_name().and_then(|v| v.to_str()),
                        Some("target" | ".git" | ".weirdo")
                    ) {
                        todo.push(p)
                    }
                }
            } else if path.is_file() {
                let name = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("Invalid SDK filename")?
                    .replace('\\', "/");
                ensure!(portable(&name), "Unsupported SDK file {name}");
                zip.start_file(name, options)?;
                let n = std::io::copy(&mut fs::File::open(path)?.take(remaining + 1), &mut zip)?;
                remaining = remaining.checked_sub(n).context("SDK exceeds 64 MiB")?;
            }
        }
    }
    zip.finish()?;
    Ok(())
}
fn complete_snapshot(root: &Path, mut files: Files) -> Result<Files> {
    let snapshot = scan(root, &files.keys().cloned().collect::<Vec<_>>())?;
    let mut total = files.values().map(String::len).sum::<usize>() as u64;
    for (name, (size, _)) in snapshot.deferred {
        ensure!(
            size <= 16 * 1024 * 1024 && total + size <= LIMIT,
            "Source too large for ZIP export: {name}"
        );
        files.insert(name.clone(), fs::read_to_string(path(root, &name)?)?);
        total += size;
    }
    Ok(files)
}

#[tauri::command]
pub async fn export_project(
    app: AppHandle,
    projects: State<'_, Projects>,
    id: String,
    files: Files,
) -> Result<(), Error> {
    let p = projects.get(&id, false)?;
    let files = complete_snapshot(&p.root, files)?;
    if let Some(location) = app
        .dialog()
        .file()
        .set_file_name(format!("{}.zip", p.name))
        .add_filter("Project ZIP", &["zip"])
        .blocking_save_file()
    {
        let path = location.into_path().context("Choose a local file")?;
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        pack(temp.as_file_mut(), &p.root, files)?;
        temp.persist(path)?;
    }
    Ok(())
}

#[test]
fn round_trip() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let zip = root.join("snapshot.zip");
    let output = root.join("out");
    fs::create_dir_all(root.join("vendor/weird-hal"))?;
    fs::create_dir_all(root.join(".cargo"))?;
    fs::write(root.join(".cargo/config.toml"), "profile")?;
    fs::write(root.join("vendor/weird-hal/Cargo.toml"), "original")?;
    fs::write(root.join("vendor/weird-hal/.gitignore"), "/target")?;
    let files = Files::from([
        ("weird.toml".into(), "config".into()),
        ("src/main.rs".into(), "edited".into()),
    ]);
    fs::write(root.join("weird.toml"), "config")?;
    fs::create_dir(root.join("src"))?;
    let large = "x".repeat(300 * 1024);
    fs::write(root.join("src/table.rs"), &large)?;
    pack(
        fs::File::create(&zip)?,
        &root,
        complete_snapshot(&root, files.clone())?,
    )?;

    unpack(fs::File::open(&zip)?, &output)?;
    assert_eq!(read(&output)?, files);
    assert_eq!(fs::read_to_string(output.join("src/table.rs"))?, large);
    assert_eq!(
        fs::read_to_string(output.join(".cargo/config.toml"))?,
        "profile"
    );
    assert_eq!(
        fs::read_to_string(output.join("vendor/weird-hal/Cargo.toml"))?,
        "original"
    );
    for bad in [
        "src/../outside",
        "vendor/weird-hal/.git/config",
        "src/CON.rs",
        "D:/src/main.rs",
    ] {
        assert!(!portable(bad));
    }
    Ok(())
}
