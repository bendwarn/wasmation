use crate::{server, vision};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use rustomation::ipc;
use serde_json::json;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{self, IsTerminal, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const BUNDLE_BUILD: u64 = 2;
const SERVICE_BINARY: &str = "Contents/MacOS/rustomation-service";

#[derive(Parser)]
struct Args {
    #[arg(long)]
    update: bool,
    #[arg(long)]
    client: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

struct Installation {
    installed: bool,
    backup: Option<PathBuf>,
}

pub fn run(args: impl Iterator<Item = OsString>) -> Result<()> {
    let args =
        Args::try_parse_from(std::iter::once("rustomation-service --install".into()).chain(args))?;
    let state = ipc::directory()?;
    let app = ipc::service_app()?;
    let identity = std::env::var_os("CODESIGN_IDENTITY")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".into());
    let result = install(
        &state,
        &app,
        &std::env::current_exe()?,
        &identity,
        args.update,
    )?;
    let client = args
        .client
        .as_deref()
        .map(|path| register(&state, path))
        .transpose()?;
    if args.json {
        println!(
            "{}",
            json!({"app": app, "installed": result.installed, "backup": result.backup, "client": client})
        );
        return Ok(());
    }
    if let Some(backup) = result.backup {
        println!("上一版備份在 {}", backup.display());
    }
    let action = if result.installed {
        "已安裝"
    } else {
        "保留已安裝的"
    };
    println!("{action} {}", app.display());
    if let Some(client) = client {
        println!("已允許 {}", client.display());
    }
    if result.installed
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && !state.join("ocr.json").exists()
        && let Err(error) = vision::settings::setup(&[], false)
    {
        eprintln!("OCR 語言驗證未完成，可用 rustomation ocr-setup 重試 · {error:#}");
    }
    Ok(())
}

fn register(state: &Path, path: &Path) -> Result<PathBuf> {
    ipc::check_directory(state)?;
    let client = path.canonicalize().context("找不到要登記的 CLI 執行檔")?;
    let metadata = client.metadata()?;
    ensure!(
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        "請指定可執行的 CLI 檔案"
    );
    let entry = client.to_str().context("CLI 路徑必須是 UTF-8")?;
    ensure!(!entry.contains(['\r', '\n']), "CLI 路徑不能含有換行");
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(state.join("clients"))
        .context("無法開啟 CLI 允許清單")?;
    ensure!(file.metadata()?.is_file(), "CLI 允許清單必須是一般檔案");
    file.lock()?;
    let mut entries = String::new();
    file.read_to_string(&mut entries)?;
    if !entries.lines().any(|line| line == entry) {
        let separator = if entries.is_empty() || entries.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        file.write_all(format!("{separator}{entry}\n").as_bytes())?;
    }
    Ok(client)
}

fn install(
    state: &Path,
    app: &Path,
    binary: &Path,
    identity: &OsStr,
    update: bool,
) -> Result<Installation> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state)?;
    ipc::check_directory(state)?;
    ensure!(!app.is_symlink(), "拒絕透過符號連結安裝服務");
    ensure!(
        !app.exists() || app.is_dir(),
        "服務套件路徑已被其他檔案占用"
    );
    if app.is_dir() && !update {
        return keep_installed(app);
    }

    let parent = app.parent().context("缺少服務套件的上層目錄")?;
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".rustomation.")
        .tempdir_in(parent)?;
    let bundle = staging
        .path()
        .join(app.file_name().context("缺少服務套件名稱")?);
    fs::create_dir_all(bundle.join("Contents/MacOS"))?;
    let staged_binary = bundle.join(SERVICE_BINARY);
    fs::copy(binary, &staged_binary).context("無法複製背景服務執行檔")?;
    fs::set_permissions(staged_binary, Permissions::from_mode(0o755))?;
    let plist = bundle.join("Contents/Info.plist");
    fs::write(&plist, info_plist())?;
    command_output(
        Command::new("/usr/bin/plutil").arg("-lint").arg(&plist),
        "驗證服務套件設定",
    )?;
    command_output(
        Command::new("/usr/bin/codesign")
            .args(["--force", "--sign"])
            .arg(identity)
            .arg(&bundle),
        "簽署服務套件",
    )?;
    verify_signature(&bundle)?;

    let result = server::install_bundle(state, &bundle, app, update);
    let backup = staging.path().join("previous-service-backup");
    let backup = if backup.exists() {
        let _ = staging.keep();
        Some(backup)
    } else {
        None
    };
    if result? {
        Ok(Installation {
            installed: true,
            backup,
        })
    } else {
        keep_installed(app)
    }
}

fn keep_installed(app: &Path) -> Result<Installation> {
    verify_signature(app)?;
    let version = command_output(
        Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleVersion"])
            .arg(app.join("Contents/Info.plist")),
        "讀取服務套件版本",
    )?;
    ensure!(
        version
            .trim()
            .parse::<u64>()
            .is_ok_and(|n| n >= BUNDLE_BUILD),
        "服務套件版本過舊，請關閉閒置服務後執行 rustomation service install --update"
    );
    Ok(Installation {
        installed: false,
        backup: None,
    })
}

fn verify_signature(app: &Path) -> Result<()> {
    command_output(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(app),
        "驗證服務套件簽章",
    )?;
    Ok(())
}

fn command_output(command: &mut Command, action: &str) -> Result<String> {
    let output = command.output().with_context(|| format!("無法{action}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        output.status.success(),
        "{action}失敗（{}）\n{}{}",
        output.status,
        stderr,
        stdout
    );
    Ok(stdout.into_owned())
}

fn info_plist() -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.bendwarn.rustomation.service</string>
  <key>CFBundleExecutable</key><string>rustomation-service</string>
  <key>CFBundleDisplayName</key><string>Rustomation Service</string>
  <key>CFBundleName</key><string>Rustomation Service</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{BUNDLE_BUILD}</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_installer_signs_the_bundle_and_registers_the_cli_once() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = temp.path().join("state");
        let app = temp.path().join("Apps/Rustomation Service.app");
        let binary = std::env::current_exe()?;
        let identity = OsStr::new("-");
        let initial = install(&state, &app, &binary, identity, false)?;
        assert!(initial.installed && initial.backup.is_none());
        verify_signature(&app)?;

        let cli = register(&state, &binary)?;
        register(&state, &binary)?;
        assert_eq!(
            fs::read_to_string(state.join("clients"))?,
            format!("{}\n", cli.display())
        );

        let kept = install(&state, &app, Path::new("unused"), identity, false)?;
        assert!(!kept.installed && kept.backup.is_none());
        let updated = install(&state, &app, &binary, identity, true)?;
        assert!(updated.installed);
        verify_signature(&updated.backup.context("缺少舊版服務備份")?)?;
        verify_signature(&app)?;
        Ok(())
    }
}
