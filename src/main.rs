mod cli;
mod compiler;
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "macos")]
mod permissions;
mod planner;
mod run;
mod selector;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(target_os = "macos")]
mod vision;
#[cfg(feature = "desktop")]
mod worker;

use anyhow::{Context, Result};
use std::path::PathBuf;

fn cache_dir() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("找不到使用者快取目錄")?
        .join("dev.bendwarn.rustomation"))
}

fn main() -> Result<()> {
    cli::run()
}
