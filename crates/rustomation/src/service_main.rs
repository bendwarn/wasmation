#[cfg(target_os = "macos")]
use rustomation::{permissions, planner, run, vision};
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "macos")]
mod server;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    if let Some(result) = vision::worker_entrypoint() {
        return result;
    }
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    if command.as_deref() == Some(std::ffi::OsStr::new("--ocr-setup")) {
        anyhow::ensure!(args.next().is_none(), "多餘的 OCR 安裝參數");
        return vision::settings::setup(&[], false);
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--install-staged-bundle")) {
        let bundle = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("缺少服務套件路徑"))?;
        anyhow::ensure!(args.next().is_none(), "多餘的服務安裝參數");
        return server::install_staged_bundle(std::path::Path::new(&bundle));
    }
    server::serve()
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Rustomation Service 目前只支援 macOS")
}
