use crate::{Error, cli, projects::Projects};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, State, ipc::Channel};
#[derive(Default)]
pub struct Jobs(Mutex<HashMap<String, Option<Arc<Mutex<Child>>>>>);
impl Jobs {
    pub fn ensure_idle(&self) -> Result<()> {
        ensure!(
            self.0.lock().unwrap().is_empty(),
            "Finish the current build or upload first."
        );
        Ok(())
    }
}
fn stop(child: &mut Child) {
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    let _ = std::process::Command::new("taskkill.exe")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .status();
    let _ = child.kill();
}
#[tauri::command]
pub fn cancel(id: String, jobs: State<Jobs>) {
    if let Some(Some(child)) = jobs.0.lock().unwrap().get(&id) {
        stop(&mut child.lock().unwrap());
    }
}
fn stream(reader: impl Read, log: Channel<String>) -> Vec<Value> {
    let mut reports = Vec::new();
    for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
        if let Ok(value) = serde_json::from_slice::<Value>(&line)
            && value["version"] == 1
            && matches!(value["event"].as_str(), Some("artifact" | "fabric"))
        {
            reports.push(value);
            continue;
        }
        let _ = log.send(String::from_utf8_lossy(&line).trim_end().to_owned());
    }
    reports
}
fn artifact(root: &Path, report: &Value) -> Result<PathBuf> {
    let p =
        PathBuf::from(report["path"].as_str().context("Invalid build report")?).canonicalize()?;
    ensure!(
        p.starts_with(root.join("target/weirdo").canonicalize()?) && p.starts_with(root),
        "Unexpected build output"
    );
    Ok(p)
}
fn bytes(path: &Path, root: &Path) -> Result<Vec<u8>> {
    ensure!(
        path.canonicalize()?.starts_with(root) && path.metadata()?.len() <= 16 * 1024 * 1024,
        "Invalid firmware path or size"
    );
    Ok(fs::read(path)?)
}
fn results(root: &Path, reports: &[Value]) -> Result<Value> {
    let find = |event: &str| {
        reports
            .iter()
            .rev()
            .find(|v| v["event"] == event)
            .context("Missing CLI build report. Rebuild the bundled CLI.")
    };
    let report = find("artifact")?;
    let elf = artifact(root, report)?;
    let (elf, bin) = if elf.extension().is_some_and(|x| x == "wapp") {
        (elf.with_extension("elf"), elf)
    } else if elf.extension().is_some_and(|x| x == "aic") {
        (elf.with_extension(""), elf)
    } else {
        let bin = elf.with_extension("bin");
        (elf, bin)
    };
    let packed = elf.file_name().is_some_and(|n| n == "micropython");
    let fabric = if packed {
        bytes(&elf.with_file_name("micropython-vm.bin"), root)?
    } else if report["target"] == "diretta" && reports.iter().any(|v| v["event"] == "fabric") {
        bytes(&artifact(root, find("fabric")?)?, root)?
    } else {
        vec![]
    };
    Ok(
        json!({"elf":bytes(&elf,root)?,"image":bytes(&bin,root)?,"extension":bin.extension().and_then(|s|s.to_str()),"fabric":fabric,"packed":packed,"boot":report["boot"],"manual_upload":report["manual_upload"],"target":report["target"],"board":report["board"]}),
    )
}
#[tauri::command]
pub async fn task(
    app: AppHandle,
    projects: State<'_, Projects>,
    jobs: State<'_, Jobs>,
    id: String,
    action: String,
    port: Option<String>,
    file: Option<String>,
    log: Channel<String>,
) -> Result<Value, Error> {
    let project = projects.get(&id, true)?;
    let mut cmd = cli(&app)?;
    cmd.current_dir(&project.root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let build = action.starts_with("build");
    match action.as_str() {
        "build" => {
            cmd.arg("build").env("WEIRDO_OUTPUT", "json-v1");
        }
        "build-debug" => {
            cmd.args(["build", "--debug"])
                .env("WEIRDO_OUTPUT", "json-v1");
        }
        "prove" => {
            cmd.args(["prove", "--json"]).args(file);
        }
        "built" => {
            cmd.args(["sim", "--built", "--json"]).args(file);
        }
        "compare" => {
            let recording = project.root.join("target/weirdo/recording.json");
            fs::create_dir_all(project.root.join("target/weirdo"))?;
            fs::write(&recording, file.context("Missing recording")?)?;
            cmd.args(["compare", "--json"]).arg(recording);
        }
        "sync" => {
            cmd.arg("sync");
        }
        "info" | "run" | "flash" | "debug" => {
            if let Some(port) = port {
                cmd.arg("--port").arg(port);
            }
            match action.as_str() {
                "debug" => cmd.args(["flash", "--debug"]),
                action => cmd.arg(action),
            };
            if action == "run" {
                cmd.arg("--no-monitor");
            }
        }
        _ => return Err(anyhow::anyhow!("Unknown task").into()),
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let (child, stdout, stderr) = {
        let mut jobs = jobs.0.lock().unwrap();
        if jobs.contains_key(&id) {
            return Err(anyhow::anyhow!("A task is already running for this project").into());
        }
        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let child = Arc::new(Mutex::new(child));
        jobs.insert(
            id.clone(),
            (build || ["prove", "compare", "built"].contains(&action.as_str()))
                .then(|| child.clone()),
        );
        (child, stdout, stderr)
    };
    let output = log.clone();
    let out = std::thread::spawn(move || stream(stdout, output));
    let err = std::thread::spawn(move || stream(stderr, log));
    let status = tauri::async_runtime::spawn_blocking(move || {
        loop {
            match child.lock().unwrap().try_wait() {
                Ok(Some(s)) => break Ok(s),
                Err(e) => break Err(e),
                _ => (),
            }
            std::thread::sleep(Duration::from_millis(60))
        }
    })
    .await;
    jobs.0.lock().unwrap().remove(&id);
    let reports = out.join().unwrap_or_default();
    let _ = err.join();
    let status = status??;
    if !status.success() {
        return Err(anyhow::anyhow!("weirdo {action} exited with {status}").into());
    }
    if build {
        Ok(results(&project.root, &reports)?)
    } else {
        Ok(Value::Null)
    }
}

/// What `weirdo circuit` reports about the project's circuit.
#[tauri::command]
pub async fn circuit(
    app: AppHandle,
    projects: State<'_, Projects>,
    id: String,
) -> Result<Value, Error> {
    let project = projects.get(&id, true)?;
    let mut cmd = cli(&app)?;
    cmd.current_dir(&project.root)
        .args(["circuit", "--json"])
        .stdin(Stdio::null());
    let output = tauri::async_runtime::spawn_blocking(move || cmd.output()).await??;
    if !output.status.success() {
        let log = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow::anyhow!("{}", log.trim()).into());
    }
    Ok(serde_json::from_slice(&output.stdout).context("Invalid circuit report")?)
}
