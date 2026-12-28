#[cfg(target_os = "macos")]
use rustomation::{permissions, planner, run, vision};
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "macos")]
mod server;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    server::serve()
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Rustomation Service 目前只支援 macOS")
}
