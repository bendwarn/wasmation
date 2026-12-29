mod cli;
use rustomation::{compiler, planner, run, selector};
#[cfg(target_os = "macos")]
use rustomation::{permissions, vision};
#[cfg(target_os = "macos")]
mod client;
#[cfg(feature = "desktop")]
mod ui;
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
    #[cfg(target_os = "macos")]
    if let Some(result) = vision::worker_entrypoint() {
        return result;
    }
    cli::run()
}
