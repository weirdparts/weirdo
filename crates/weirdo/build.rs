//! Embed the SDK sources needed by presets and agents. Cargo's include_bytes!
//! handles the bytes; no external archiver or original runtime checkout is used.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn collect(root: &Path, path: &Path, files: &mut Vec<PathBuf>) {
    // The host compiler and its data ship together in their own release.
    if path == root.join("crates/weird-agrv2k") {
        return;
    }
    if path.is_dir() {
        // Never watch a workspace root recursively: that includes target/ and
        // would rebuild weirdo after every Cargo invocation.
        if path.components().any(|part| part.as_os_str() == "src")
            || path == root.join("runtimes/arduino/core")
            || path == root.join("runtimes/micropython")
            || matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some("templates" | "board-definitions")
            )
        {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        let mut entries: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            if !["target", ".git", ".weirdo", "__pycache__"]
                .iter()
                .any(|name| entry.file_name().unwrap() == *name)
            {
                collect(root, &entry, files);
            }
        }
    } else if path.is_file() {
        println!("cargo:rerun-if-changed={}", path.display());
        files.push(path.strip_prefix(root).unwrap().to_owned());
    }
}
const CLI: &str = "crates/weirdo/Cargo.toml";
// The host compiler lives in the development workspace only. Keep an exported
// SDK a valid, independently locked workspace, including when built from itself.
fn sdk_manifests(root: &Path, out: &Path) {
    use toml_edit::{Array, DocumentMut, value};

    const ENGINE: &str = "weird-agrv2k";
    let read = |path: &str| {
        fs::read_to_string(root.join(path))
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap()
    };
    let mut cli = read(CLI);
    cli["dependencies"].as_table_mut().unwrap().remove(ENGINE);
    for feature in ["default", "layout"] {
        cli["features"][feature] = value(Array::new());
    }
    fs::write(out.join("weirdo.toml"), cli.to_string()).unwrap();

    let mut manifest = read("Cargo.toml");
    manifest["workspace"]["members"]
        .as_array_mut()
        .unwrap()
        .retain(|member| member.as_str() != Some("crates/weird-agrv2k"));
    for (_, profile) in manifest["profile"].as_table_mut().unwrap().iter_mut() {
        if let Some(packages) = profile.get_mut("package").and_then(|p| p.as_table_mut()) {
            packages.remove(ENGINE);
        }
    }
    fs::write(out.join("Cargo.toml"), manifest.to_string()).unwrap();
}

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../..")
        .canonicalize()
        .unwrap();
    let mut files = Vec::new();
    for relative in [
        "Cargo.toml",
        "Cargo.lock",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "README.md",
        "rust-toolchain.toml",
        "src",
        "crates",
        "boards",
        "board-definitions",
        "examples",
        "factory",
        "runtimes",
    ] {
        collect(&root, &root.join(relative), &mut files);
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    sdk_manifests(&root, &out);
    // Cargo resolves the SDK independently (scripts/sdk-lock.sh). An SDK
    // building itself already has that lock at its workspace root.
    let lock = if root.join("crates/weird-agrv2k").is_dir() {
        root.join("sdk/Cargo.lock")
    } else {
        root.join("Cargo.lock")
    };
    println!("cargo:rerun-if-changed={}", lock.display());
    files.sort();
    let mut source = String::from("const FILES: &[(&str, &[u8])] = &[\n");
    for file in files {
        let relative = file.to_str().unwrap().replace('\\', "/");
        source.push_str(&format!(
            "({relative:?}, include_bytes!({:?})),\n",
            match relative.as_str() {
                "Cargo.toml" => out.join(file),
                CLI => out.join("weirdo.toml"),
                "Cargo.lock" => lock.clone(),
                _ => root.join(file),
            }
        ));
    }
    source.push_str("];\n");
    fs::write(out.join("sdk.rs"), source).unwrap();
}
