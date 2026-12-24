use crate::{Error, projects::Projects};
use anyhow::{Result, ensure};
use std::{path::Path, process::Command};
use tauri::{AppHandle, State};
fn git(app: &AppHandle, root: &Path) -> Result<Command> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env("PATH", crate::tools_path(app)?)
        .env("GIT_TERMINAL_PROMPT", "0");
    Ok(cmd)
}
fn run(c: &mut Command) -> Result<String> {
    let result = c.output()?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}
pub fn clone(app: &AppHandle, root: &Path, url: &str) -> Result<()> {
    let slug = url.strip_prefix("https://github.com/").unwrap_or(url);
    ensure!(
        slug.split('/').count() == 2
            && slug.split('/').all(|s| !s.is_empty()
                && !s.starts_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
        "Use owner/repository"
    );
    run(git(app, root)?.args(["clone", "--", &format!("https://github.com/{slug}")]))?;
    Ok(())
}
#[tauri::command]
pub async fn git_action(
    app: AppHandle,
    projects: State<'_, Projects>,
    id: String,
    operation: String,
    value: String,
) -> Result<String, Error> {
    let root = projects.get(&id, true)?.root;
    let mut cmd = git(&app, &root)?;
    if operation != "init" {
        let top = run(git(&app, &root)?.args(["rev-parse", "--show-toplevel"]))?;
        if Path::new(top.trim()).canonicalize()? != root {
            return Err(anyhow::anyhow!("Open the repository root to use source control").into());
        }
    }
    cmd.arg("--literal-pathspecs");
    match operation.as_str() {
        "init" => cmd.args(["init", "-b", "main"]),
        "status" => cmd.args([
            "status",
            "--porcelain=v1",
            "--branch",
            "--no-renames",
            "-z",
            "--untracked-files=all",
        ]),
        "stage" => cmd.args(["add", "--", &value]),
        "unstage" => cmd.args(["reset", "--", &value]),
        "diff" => cmd.args(["diff", "--no-ext-diff", "--", &value]),
        "staged" => cmd.args(["diff", "--cached", "--no-ext-diff", "--", &value]),
        "head" => cmd.args(["show", &format!("HEAD:{value}")]),
        "index" => cmd.args(["show", &format!(":{value}")]),
        "commit" => cmd.args(["commit", "-m", &value]),
        "branch" => cmd.args(["switch", "-c", &value]),
        "fetch" => cmd.arg("fetch"),
        "pull" => cmd.args(["pull", "--ff-only"]),
        "push" => cmd.args(["push", "--set-upstream", "origin", "HEAD"]),
        _ => return Err(anyhow::anyhow!("Unknown Git action").into()),
    };
    Ok(run(&mut cmd)?)
}
