//! Only directories selected in the native picker or created by the CLI become projects.
pub mod archive;
use crate::{Error, cli};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Files = BTreeMap<String, String>;
// Track unopened sources without reading their contents on every refresh.
type Deferred = BTreeMap<String, (u64, std::time::SystemTime)>;
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub root: PathBuf,
    pub name: String,
    pub trusted: bool,
    #[serde(skip)]
    pub files: Files,
    #[serde(skip)]
    pub deferred: Deferred,
}
#[derive(Default)]
pub struct Projects(pub Mutex<BTreeMap<String, Project>>);
impl Projects {
    pub fn get(&self, id: &str, execute: bool) -> Result<Project> {
        let map = self.0.lock().unwrap();
        let p = map.get(id).context("Open the project folder first")?;
        ensure!(
            !execute || p.trusted,
            "Trust this project before running tools"
        );
        ensure!(
            p.root.canonicalize()? == p.root,
            "Project folder moved. Reopen it."
        );
        Ok(p.clone())
    }
}
fn permitted(name: &str) -> bool {
    if name.is_empty()
        || name.contains([':', '\\', '\0'])
        || name
            .split('/')
            .any(|s| s.is_empty() || s.starts_with('.') || s.ends_with([' ', '.']))
    {
        return false;
    }
    matches!(
        name,
        "Cargo.toml"
            | "Cargo.lock"
            | "build.rs"
            | "weird.toml"
            | "weird.lock"
            | "README.md"
            | "memory.x"
            | "link.x"
    ) || (matches!(
        name.split('/').next(),
        Some("src" | "boards" | "libraries" | "fabric" | "include" | "examples")
    ) && matches!(
        name.rsplit('.').next(),
        Some(
            "rs" | "toml"
                | "cpp"
                | "c"
                | "h"
                | "hpp"
                | "ino"
                | "py"
                | "v"
                | "sv"
                | "s"
                | "S"
                | "x"
                | "inc"
                | "txt"
                | "md"
                | "properties"
                | "json"
                | "pcf"
        )
    ))
}
fn path(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(permitted(name), "Unsupported project path: {name}");
    let mut path = root.to_path_buf();
    for component in name.split('/') {
        path.push(component);
        match path.symlink_metadata() {
            Ok(m) => ensure!(
                !m.is_symlink() && path.canonicalize()?.starts_with(root),
                "File outside project: {name}"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}
fn read(root: &Path) -> Result<Files> {
    Ok(scan(root, &[])?.files)
}
#[derive(Serialize)]
pub struct Scan {
    files: Files,
    deferred: Deferred,
}
fn scan(root: &Path, loaded: &[String]) -> Result<Scan> {
    let mut deferred = Deferred::new();
    let mut files = Files::new();
    let mut todo = vec![root.to_path_buf()];
    let mut bytes = 0;
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let p = entry.path();
            let Some(name) = p.strip_prefix(root)?.to_str().map(|v| v.replace('\\', "/")) else {
                continue;
            };
            let kind = entry.file_type()?;
            if kind.is_dir()
                && name.split('/').count() < 16
                && permitted(&format!("{name}/file.rs"))
                && !matches!(
                    entry.file_name().to_str(),
                    Some("target" | "node_modules" | "vendor")
                )
                && p.canonicalize()?.starts_with(root)
            {
                todo.push(p);
            } else if kind.is_file() && permitted(&name) {
                let metadata = entry.metadata()?;
                let len = metadata.len();
                let eager = matches!(
                    name.as_str(),
                    "weird.toml"
                        | "src/main.rs"
                        | "src/main.cpp"
                        | "src/main.ino"
                        | "src/main.py"
                        | "Cargo.toml"
                ) || name.starts_with("boards/");
                if !eager
                    && !loaded.contains(&name)
                    && (len > 256 * 1024 || bytes + len > 2 * 1024 * 1024 || files.len() >= 256)
                {
                    deferred.insert(name, (len, metadata.modified()?));
                    continue;
                }
                ensure!(
                    len <= 16 * 1024 * 1024 && bytes + len <= 64 * 1024 * 1024,
                    "Open fewer large source files to stay below 64 MiB"
                );
                bytes += len;
                if let Ok(text) = fs::read_to_string(path(root, &name)?) {
                    files.insert(name, text);
                }
            }
        }
    }
    ensure!(
        files.contains_key("weird.toml"),
        "Choose a Weirdo project containing weird.toml"
    );
    Ok(Scan { files, deferred })
}
#[tauri::command]
pub async fn source_file(
    id: String,
    name: String,
    projects: State<'_, Projects>,
) -> Result<String, Error> {
    let root = projects.get(&id, false)?.root;
    let p = path(&root, &name)?;
    if !p.is_file() || p.metadata()?.len() > 16 * 1024 * 1024 {
        return Err(anyhow::anyhow!("Open files up to 16 MiB in the editor").into());
    }
    Ok(fs::read_to_string(p)?)
}
#[tauri::command]
pub async fn inspect_project(
    app: AppHandle,
    id: String,
    projects: State<'_, Projects>,
) -> Result<serde_json::Value, Error> {
    let p = projects.get(&id, false)?;
    let out = cli(&app)?
        .current_dir(&p.root)
        .args(["board", "config"])
        .env("WEIRDO_OUTPUT", "json-v1")
        .output()?;
    crate::desktop::ensure_ok(&out)?;
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn write(root: &Path, old: &Files, new: &Files) -> Result<()> {
    let mut changes = vec![];
    for name in old
        .keys()
        .chain(new.keys().filter(|k| !old.contains_key(*k)))
    {
        if old.get(name) == new.get(name) {
            continue;
        }
        ensure!(
            new.contains_key(name) || name.starts_with("src/"),
            "Cannot remove {name}"
        );
        let p = path(root, name)?;
        let actual = match fs::read_to_string(&p) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        ensure!(
            actual.as_ref() == old.get(name),
            "{name} changed on disk. Review the conflict before saving."
        );
        changes.push((p, new.get(name)));
    }
    for (p, text) in changes {
        if let Some(s) = text {
            let parent = p.parent().unwrap();
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(s.as_bytes())?;
            if let Ok(m) = p.metadata() {
                file.as_file().set_permissions(m.permissions())?;
            }
            file.as_file().sync_all()?;
            file.persist(p)?;
        } else {
            fs::remove_file(p)?;
        }
    }
    Ok(())
}
fn remember(app: &AppHandle, projects: &Projects, root: PathBuf, created: bool) -> Result<Project> {
    let root = root.canonicalize()?;
    let id: String = Sha256::digest(root.to_string_lossy().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let name = root
        .file_name()
        .context("Choose a project folder")?
        .to_string_lossy()
        .into_owned();
    let Scan { files, deferred } = scan(&root, &[])?;
    let mut map = projects.0.lock().unwrap();
    let trusted = created || map.get(&id).is_some_and(|p| p.trusted);
    let p = Project {
        id: id.clone(),
        name,
        root,
        trusted,
        files,
        deferred,
    };
    map.insert(
        id,
        Project {
            files: Files::new(),
            deferred: Deferred::new(),
            ..p.clone()
        },
    );
    #[cfg(debug_assertions)]
    if std::env::var_os("WEIRDWARE_SMOKE").is_some() {
        return Ok(p);
    }
    let dir = app.path().app_data_dir()?;
    fs::create_dir_all(&dir)?;
    let mut f = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&mut f, &*map)?;
    f.persist(dir.join("folders.json"))?;
    Ok(p)
}
#[derive(Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    project: Project,
    files: Files,
    deferred: Deferred,
}
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Named IPC arguments include injected Tauri state"
)]
pub async fn open_project(
    app: AppHandle,
    projects: State<'_, Projects>,
    id: Option<String>,
    starter: Option<[String; 3]>,
    clone_url: Option<String>,
    import_zip: Option<bool>,
    choose_parent: Option<bool>,
    custom: Option<String>,
) -> Result<Snapshot, Error> {
    let (root, created) = if let Some(id) = id {
        (projects.get(&id, false)?.root, false)
    } else if import_zip == Some(true) {
        (archive::import(&app)?, false)
    } else if let Some([name, board, runtime]) = starter {
        ensure_name(&name)?;
        let parent = if choose_parent.unwrap_or(false) {
            app.dialog()
                .file()
                .blocking_pick_folder()
                .context("No parent folder selected")?
                .into_path()
                .context("Choose a local folder")?
        } else if let Some(path) = std::env::var_os("WEIRDWARE_PROJECTS") {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(anyhow::anyhow!("WEIRDWARE_PROJECTS must be an absolute path").into());
            }
            path
        } else {
            // Minimal Linux desktops can have no XDG documents directory.
            app.path()
                .document_dir()
                .or_else(|_| app.path().home_dir())?
                .join("Weirdware")
        };
        #[cfg(debug_assertions)]
        let parent = if std::env::var_os("WEIRDWARE_SMOKE").is_some() {
            app.state::<tempfile::TempDir>().path().to_path_buf()
        } else {
            parent
        };
        fs::create_dir_all(&parent)?;
        let dest = parent.join(&name);
        if dest.try_exists()? {
            return Err(anyhow::anyhow!("A project named {name} already exists").into());
        }
        let mut init = cli(&app)?;
        init.current_dir(&parent).arg("init");
        match custom.as_deref() {
            Some("d121bav" | "d121bbv") => {
                init.args(["--custom", "--chip", custom.as_deref().unwrap()]);
            }
            Some("chiare" | "diretta") => {
                init.args(["--custom", "--from", custom.as_deref().unwrap()]);
            }
            None if matches!(board.as_str(), "chiare" | "diretta") => {
                init.args(["--board", &board]);
            }
            _ => return Err(anyhow::anyhow!("Select a supported board or chip").into()),
        }
        let out = init.args(["--runtime", &runtime, "--", &name]).output()?;
        if !out.status.success() {
            return Err(anyhow::anyhow!("{}", String::from_utf8_lossy(&out.stderr)).into());
        }
        (dest, true)
    } else {
        let folder = app
            .dialog()
            .file()
            .blocking_pick_folder()
            .context("No folder selected")?
            .into_path()
            .context("Select a local directory")?;
        if let Some(url) = clone_url {
            let name = url
                .trim_end_matches(".git")
                .split('/')
                .next_back()
                .unwrap_or("");
            ensure_name(name)?;
            let dest = folder.join(name);
            crate::git::clone(&app, &folder, &url)?;
            (dest, false)
        } else {
            (folder, false)
        }
    };
    let mut project = remember(&app, &projects, root, created)?;
    let files = std::mem::take(&mut project.files);
    let deferred = std::mem::take(&mut project.deferred);
    Ok(Snapshot {
        project,
        files,
        deferred,
    })
}
fn ensure_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 100
            && !name.starts_with(['.', '-'])
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
            && !name.ends_with([' ', '.']),
        "Use a simple project name"
    );
    Ok(())
}
#[tauri::command]
pub fn trust_project(id: String, projects: State<Projects>) -> Result<(), Error> {
    projects
        .0
        .lock()
        .unwrap()
        .get_mut(&id)
        .context("Missing folder")?
        .trusted = true;
    Ok(())
}
#[tauri::command]
pub async fn save_project(
    id: String,
    files: Files,
    base: Files,
    projects: State<'_, Projects>,
) -> Result<(), Error> {
    let root = projects.get(&id, false)?.root;
    write(&root, &base, &files)?;
    Ok(())
}
#[tauri::command]
pub async fn disk_files(
    id: String,
    loaded: Option<Vec<String>>,
    projects: State<'_, Projects>,
) -> Result<Scan, Error> {
    Ok(scan(
        &projects.get(&id, false)?.root,
        &loaded.unwrap_or_default(),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_paths() {
        for bad in [
            "../weird.toml",
            "/src/file.rs",
            "src/../config.rs",
            "src/a.rs:stream",
            "src/a\\test.rs",
            ".git/config",
            "src/.git/config.rs",
            "vendor/test.rs",
        ] {
            assert!(!permitted(bad), "{bad}")
        }
    }
    #[test]
    fn large_source_loads_on_demand_and_survives_other_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let large = "x".repeat(256 * 1024 + 1);
        fs::write(root.join("weird.toml"), "v1").unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/table.rs"), &large).unwrap();
        let snap = scan(&root, &[]).unwrap();
        assert_eq!(snap.deferred.len(), 1);
        assert!(snap.deferred.contains_key("src/table.rs"));
        assert!(!snap.files.contains_key("src/table.rs"));
        let mut next = snap.files.clone();
        next.insert("weird.toml".into(), "v2".into());
        write(&root, &snap.files, &next).unwrap();
        let loaded = snap.deferred.keys().cloned().collect::<Vec<_>>();
        let full = scan(&root, &loaded).unwrap();
        assert!(full.deferred.is_empty());
        assert_eq!(full.files["src/table.rs"], large);
        fs::write(root.join("src/table.rs"), large + "x").unwrap();
        assert_ne!(snap.deferred, scan(&root, &[]).unwrap().deferred);
    }
    #[test]
    fn conflict_before_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path().canonicalize().unwrap();
        fs::write(r.join("weird.toml"), "v1").unwrap();
        let base = read(&r).unwrap();
        let mut changed = base.clone();
        changed.insert("src/main.rs".into(), "new".into());
        changed.insert("weird.toml".into(), "v2".into());
        fs::write(r.join("weird.toml"), "external").unwrap();
        assert!(write(&r, &base, &changed).is_err());
        assert!(!r.join("src").exists());
        fs::write(r.join("weird.toml"), "v1").unwrap();
        write(&r, &base, &changed).unwrap();
        assert_eq!(read(&r).unwrap(), changed);
    }
    #[cfg(unix)]
    #[test]
    fn refuse_link() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::os::unix::fs::symlink(&root, root.join("src")).unwrap();
        assert!(path(&root, "src/main.rs").is_err())
    }
}

#[tauri::command]
pub fn reveal_project(projects: State<Projects>, id: String) -> Result<(), Error> {
    let root = projects.get(&id, false)?.root;
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    #[cfg(windows)]
    let program = "explorer.exe";
    let mut child = std::process::Command::new(program).arg(root).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
