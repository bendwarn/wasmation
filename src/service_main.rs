#[cfg(target_os = "macos")]
use rustomation::{permissions, planner, run, vision};
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "macos")]
mod installer;
#[cfg(target_os = "macos")]
mod server;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    if let Some(result) = vision::worker_entrypoint() {
        return result;
    }
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(command) if command == "--install" => installer::run(args),
        Some(_) => anyhow::bail!("不支援的背景服務參數"),
        None => server::serve(),
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Rustomation Service 目前只支援 macOS")
}
