//! Build only the guest project. The user's .rs is a module, never a Cargo manifest.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub const EXAMPLE: &str = include_str!("../templates/script/src/script.rs");
const TEMPLATE: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        include_str!("../templates/script/Cargo.toml.in"),
    ),
    ("Cargo.lock", include_str!("../templates/script/Cargo.lock")),
    ("src/lib.rs", include_str!("../templates/script/src/lib.rs")),
    ("src/api.rs", include_str!("../templates/script/src/api.rs")),
    (
        "wit/desktop.wit",
        include_str!("../templates/script/wit/desktop.wit"),
    ),
];
const ARGS: &[&str] = &[
    "build",
    "--locked",
    "--lib",
    "--target",
    "wasm32-wasip2",
    "--message-format=json",
];

pub struct Artifact {
    pub bytes: Vec<u8>,
    pub cached: bool,
    cache: PathBuf,
}

impl Artifact {
    // Only persist components which the host actually instantiated.
    pub fn remember(&self) -> Result<()> {
        if self.cached {
            return Ok(());
        }
        let dir = self.cache.parent().unwrap();
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&self.bytes)?;
        tmp.persist(&self.cache)?;
        Ok(())
    }
}

fn tool(name: &str, dir: &Path) -> Command {
    let mut command = Command::new(name);
    command.current_dir(dir).stdin(Stdio::null());
    // Processes launched outside an interactive shell can have a minimal PATH.
    let mut paths: Vec<_> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = dirs::home_dir() {
        paths.push(home.join(".cargo/bin"));
    }
    // Homebrew's rustup can be installed without links in its main bin directory.
    paths.extend(
        [
            "/opt/homebrew/bin",
            "/opt/homebrew/opt/rustup/bin",
            "/usr/local/bin",
            "/usr/local/opt/rustup/bin",
        ]
        .map(PathBuf::from),
    );
    if let Ok(path) = std::env::join_paths(paths) {
        command.env("PATH", path);
    }
    command
}

fn version(tool_name: &str, dir: &Path) -> Result<Vec<u8>> {
    let output = tool(tool_name, dir)
        .arg("-vV")
        .output()
        .with_context(|| format!("找不到 {tool_name}，請先安裝 Rust 工具鏈"))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

fn key(dir: &Path, source: &str) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(version("rustc", dir)?);
    hash.update(version("cargo", dir)?);
    hash.update(ARGS.join(" "));
    for &(name, data) in TEMPLATE {
        hash.update(name);
        hash.update(data);
    }
    hash.update(source);
    Ok(format!("{:x}", hash.finalize()))
}

fn artifact_path(reader: impl BufRead, stderr: &str, success: bool) -> Result<PathBuf> {
    let mut artifact = None;
    let mut errors = Vec::new();
    for line in reader.lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        match message["reason"].as_str() {
            Some("compiler-artifact")
                if message["target"]["name"] == "rustomation_script"
                    && message["target"]["kind"][0] == "cdylib" =>
            {
                artifact = message["filenames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .find(|name| name.ends_with(".wasm"))
                    .map(PathBuf::from);
            }
            Some("compiler-message") if message["message"]["level"] == "error" => {
                let diag = &message["message"];
                let span = diag["spans"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|s| s["is_primary"] == true && s["file_name"] == "src/script.rs");
                let pos = span
                    .map(|s| format!("第 {} 行、第 {} 欄 · ", s["line_start"], s["column_start"]))
                    .unwrap_or_default();
                errors.push(format!(
                    "{pos}{}",
                    diag["message"].as_str().unwrap_or("Rust 編譯錯誤")
                ));
            }
            _ => {}
        }
    }
    if !success {
        if errors.iter().any(|e| e.contains("can't find crate for"))
            && stderr.contains("wasm32-wasip2")
        {
            bail!("缺少 WASM 目標，請執行 rustup target add wasm32-wasip2");
        }
        if errors.is_empty() {
            bail!("Cargo 建置失敗\n{}", stderr.trim());
        }
        bail!("{}", errors.join("\n"));
    }
    artifact.context("本次編譯沒有產生 rustomation_script.wasm")
}

/// 將腳本原始碼與內建範本寫入可由 Cargo 建置的目錄。
pub fn write_project(dir: &Path, source: &str) -> Result<()> {
    fs::create_dir_all(dir.join("src"))?;
    fs::create_dir_all(dir.join("wit"))?;
    for (name, content) in TEMPLATE.iter().copied().chain([("src/script.rs", source)]) {
        let file = dir.join(name);
        if fs::read_to_string(&file).as_deref().ok() != Some(content) {
            fs::write(file, content)?;
        }
    }
    Ok(())
}

pub fn build(root: &Path, source: &str, cancelled: &crate::run::Cancel) -> Result<Artifact> {
    ensure!(!source.trim().is_empty(), "腳本內容是空的");
    let dir = root.join("build");
    fs::create_dir_all(&dir)?;
    let cache_dir = root.join("components");
    fs::create_dir_all(&cache_dir)?;
    let cache = cache_dir.join(format!("{}.wasm", key(&dir, source)?));
    if let Ok(bytes) = fs::read(&cache) {
        return Ok(Artifact {
            bytes,
            cached: true,
            cache,
        });
    }
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(root.join("compiler.lock"))?;
    lock.try_lock().context("另一個工作階段正在編譯腳本")?;
    cancelled.check()?;
    write_project(&dir, source)?;
    let mut out = tempfile::tempfile()?;
    let mut err = tempfile::tempfile()?;
    let mut cargo = tool("cargo", &dir)
        .args(ARGS)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn()?;
    let status = loop {
        if let Some(status) = cargo.try_wait()? {
            break status;
        }
        if cancelled.requested() {
            let _ = cargo.kill();
            let _ = cargo.wait();
            bail!("編譯已取消");
        }
        thread::sleep(Duration::from_millis(60));
    };
    cancelled.check()?;
    out.rewind()?;
    err.rewind()?;
    let mut stderr = String::new();
    err.read_to_string(&mut stderr)?;
    let path = artifact_path(BufReader::new(out), &stderr, status.success())?;
    Ok(Artifact {
        bytes: fs::read(path)?,
        cached: false,
        cache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_run_a_leftover_artifact() {
        let messages = br#"{"reason":"compiler-artifact","target":{"name":"rustomation_script","kind":["cdylib"]},"filenames":["stale.wasm"]}
{"reason":"compiler-message","message":{"level":"error","message":"mismatch","spans":[{"file_name":"src/script.rs","is_primary":true,"line_start":7,"column_start":2}]}}"#;
        let error = artifact_path(&messages[..], "", false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("第 7 行") && error.contains("mismatch"));
        assert!(artifact_path(&b""[..], "", true).is_err());
    }
}
