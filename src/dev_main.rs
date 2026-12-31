use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use rustomation::compiler;
use std::{ffi::OsString, path::Path, process::Command};

#[derive(Parser)]
#[command(bin_name = "cargo dev", about = "檢查腳本範本與背景派送")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// 檢查腳本範本的 WASM 匯出綁定
    #[command(after_help = "在 clippy 後可附加 Cargo 參數。")]
    Template {
        #[arg(value_enum)]
        command: TemplateCommand,
    },
    #[cfg(target_os = "macos")]
    /// 在專用 macOS 桌面驗證背景派送
    ParallelTest {
        /// 確認目前是專用且已登入的測試桌面
        #[arg(long)]
        isolated_session: bool,
    },
}

#[derive(Clone, ValueEnum)]
enum TemplateCommand {
    Clippy,
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let args: Vec<OsString> = std::env::args_os().collect();
    // Forward Cargo's arguments exactly, including its `--` separator.
    let (command_args, cargo_args) = match args.as_slice() {
        [_, task, _, forwarded @ ..] if task == "template" => (&args[..3], forwarded),
        args => (args, &[][..]),
    };
    match Cli::parse_from(command_args).task {
        Task::Template {
            command: TemplateCommand::Clippy,
        } => {
            let guest = tempfile::Builder::new()
                .prefix("wasmation-template.")
                .tempdir()?;
            compiler::write_project(guest.path(), compiler::EXAMPLE)?;
            run(
                Command::new(env!("CARGO"))
                    .current_dir(root)
                    .env("CARGO_BUILD_TARGET", "wasm32-wasip2")
                    .args(["clippy", "--locked", "--manifest-path"])
                    .arg(guest.path().join("Cargo.toml"))
                    .arg("--target-dir")
                    .arg(root.join("target/script-template"))
                    .args(cargo_args),
                "檢查腳本範本",
            )
        }
        #[cfg(target_os = "macos")]
        Task::ParallelTest { isolated_session } => {
            ensure!(
                isolated_session,
                "請在專用且已登入的 macOS 測試桌面執行 cargo dev parallel-test --isolated-session"
            );
            parallel_test(root)
        }
    }
}

#[cfg(target_os = "macos")]
fn parallel_test(root: &Path) -> Result<()> {
    let fixture = tempfile::Builder::new()
        .prefix("rustomation-fixture.")
        .tempdir_in("/private/tmp")?;
    let binary = fixture.path().join("windows");
    run(
        Command::new("xcrun")
            .args(["swiftc", "-module-cache-path"])
            .arg(fixture.path().join("modules"))
            .arg(root.join("tests/fixtures/parallel_windows.swift"))
            .arg("-o")
            .arg(&binary),
        "編譯測試視窗",
    )?;
    run(
        Command::new(env!("CARGO"))
            .current_dir(root)
            .env("RUSTOMATION_PARALLEL_FIXTURE", binary)
            .args([
                "test",
                "--locked",
                "--bin",
                "rustomation-service",
                "desktop::parallel_test::background_routes_under_foreground_input",
                "--",
                "--ignored",
                "--exact",
                "--nocapture",
            ]),
        "驗證背景派送",
    )
}

fn run(command: &mut Command, action: &str) -> Result<()> {
    let status = command.status().with_context(|| format!("無法{action}"))?;
    ensure!(status.success(), "{action}失敗（{status}）");
    Ok(())
}
