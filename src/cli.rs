use crate::{
    cache_dir, compiler,
    planner::{Point, Runtime},
    run::{Cancel, Demo, DesktopDriver, Frame, Job, Mode, Progress, Source},
};
use anyhow::{Context, Result, bail, ensure};
#[cfg(not(feature = "desktop"))]
use clap::CommandFactory;
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(
    name = "rustomation",
    version,
    about = "編譯 Rust 自動化腳本，在模擬或指定視窗中執行"
)]
struct Cli {
    /// 以 JSON 輸出結果，進度與錯誤寫入 stderr
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 列出可用視窗及其 ID
    Windows,
    /// 檢查 macOS 權限，或開啟指定的權限設定
    Permissions {
        #[arg(long, value_enum, conflicts_with = "request")]
        open: Option<Pane>,
        /// 要求權限並開啟第一個仍缺少的設定頁
        #[arg(long)]
        request: bool,
    },
    /// 編譯 .rs，驗證 WIT 後輸出 .wasm
    Build {
        script: PathBuf,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// 預覽點位，不送出點擊。預設使用模擬視窗
    Preview {
        /// .rs 或 .wasm，省略時使用內建的 18 格腳本
        script: Option<PathBuf>,
        #[arg(long, conflicts_with = "window")]
        image: Option<PathBuf>,
        #[arg(long, value_name = "ID")]
        window: Option<u64>,
    },
    /// 執行腳本，必須選擇模擬或指定真實視窗 ID
    Run(RunArgs),
    /// 使用模擬視窗執行腳本，不操作桌面
    Demo { script: Option<PathBuf> },
    #[cfg(feature = "desktop")]
    /// 開啟 Dioxus 桌面介面
    Gui,
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("target").required(true).args(["demo","window"])))]
struct RunArgs {
    /// .rs 或 .wasm，省略時使用內建的 18 格腳本
    script: Option<PathBuf>,
    /// 僅模擬點擊
    #[arg(long)]
    demo: bool,
    /// 依照 windows 列出的 ID 對該視窗實際點擊
    #[arg(long, value_name = "ID")]
    window: Option<u64>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Pane {
    Accessibility,
    ScreenRecording,
}

fn parse(mut args: Vec<OsString>) -> std::result::Result<Cli, clap::Error> {
    // Compatibility with the first desktop build's flag-only diagnostics.
    if let Some(arg) = args.get(1) {
        if arg == "--demo" {
            args[1] = "demo".into();
        } else if arg == "--preview" {
            args[1] = "preview".into();
            if args.len() > 2 && args[2] != "--json" {
                args.insert(2, "--image".into());
            }
        }
    }
    Cli::try_parse_from(args)
}

pub fn run() -> Result<()> {
    let cli = parse(std::env::args_os().collect()).unwrap_or_else(|e| e.exit());
    let json = cli.json;
    match cli.command {
        None if json => bail!("請指定子命令，例如 rustomation preview --json"),
        #[cfg(feature = "desktop")]
        Some(Action::Gui) | None => {
            crate::ui::launch();
            Ok(())
        }
        #[cfg(not(feature = "desktop"))]
        None => {
            Cli::command().print_help()?;
            Ok(())
        }
        Some(Action::Windows) => windows(json),
        Some(Action::Permissions { open, request }) => permissions(open, request, json),
        Some(Action::Build { script, output }) => build(&script, output, json),
        Some(Action::Preview {
            script,
            image,
            window,
        }) => execute(Mode::Preview, script, image, window, json),
        Some(Action::Run(args)) => execute(Mode::Execute, args.script, None, args.window, json),
        Some(Action::Demo { script }) => execute(Mode::Execute, script, None, None, json),
    }
}

fn source(path: Option<&Path>) -> Result<Source> {
    let Some(path) = path else {
        return Ok(Source::Rust(compiler::EXAMPLE.into()));
    };
    let context = || format!("無法讀取 {}", path.display());
    match path.extension().and_then(|s| s.to_str()) {
        Some("rs") => Ok(Source::Rust(
            fs::read_to_string(path).with_context(context)?,
        )),
        Some("wasm") => Ok(Source::Component(fs::read(path).with_context(context)?)),
        _ => bail!("請選擇 .rs 或 .wasm 檔案"),
    }
}

fn build(path: &Path, output: Option<PathBuf>, json: bool) -> Result<()> {
    let output = output.unwrap_or_else(|| path.with_extension("wasm"));
    ensure!(
        output.extension().is_some_and(|e| e == "wasm"),
        "輸出檔案必須是 .wasm"
    );
    let Source::Rust(text) = source(Some(path))? else {
        bail!("build 需要 .rs 腳本")
    };
    let artifact = compiler::build(&cache_dir()?, &text, &Cancel::default())?;
    Runtime::new()?.load(&artifact.bytes)?;
    artifact.remember()?;
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&artifact.bytes)?;
    tmp.persist(&output)?;
    if json {
        println!(
            "{}",
            json!({"output":output,"cached":artifact.cached,"bytes":artifact.bytes.len()})
        );
    } else {
        println!("{}", output.display());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn windows(json: bool) -> Result<()> {
    crate::desktop::permissions(false)?;
    let list = crate::desktop::Desktop::new()?.windows(None)?;
    if json {
        let rows: Vec<_> = list
            .iter()
            .map(|w| json!({"id":w.id,"pid":w.pid,"app":w.app,"title":w.title,"bounds":w.bounds}))
            .collect();
        println!("{}", json!(rows));
    } else {
        println!("ID\tPID\tAPP\tTITLE");
        for w in list {
            println!(
                "{}\t{}\t{}\t{}",
                w.id,
                w.pid,
                w.app,
                w.title.replace(char::is_control, " ")
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn permissions(open: Option<Pane>, request: bool, json: bool) -> Result<()> {
    use crate::desktop::Permission;
    match open {
        Some(Pane::Accessibility) => Permission::Accessibility.open()?,
        Some(Pane::ScreenRecording) => Permission::ScreenRecording.open()?,
        None if request => crate::desktop::permissions(true)?,
        None => {}
    }
    let status = cua_driver_sdk::current_mac_os_permission_status();
    if json {
        println!(
            "{}",
            json!({"accessibility":status.accessibility,"screen_recording":status.screen_recording})
        );
    } else {
        let label = |ok| if ok { "已允許" } else { "未允許" };
        println!(
            "輔助使用　{}\n螢幕錄製　{}",
            label(status.accessibility),
            label(status.screen_recording)
        );
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn windows(_: bool) -> Result<()> {
    bail!("視窗操作需要 macOS")
}
#[cfg(not(target_os = "macos"))]
fn permissions(_: Option<Pane>, _: bool, _: bool) -> Result<()> {
    bail!("系統權限需要 macOS")
}

fn execute(
    mode: Mode,
    script: Option<PathBuf>,
    image: Option<PathBuf>,
    window: Option<u64>,
    json: bool,
) -> Result<()> {
    let job = Job {
        source: source(script.as_deref())?,
        mode,
        cancel: Cancel::default(),
        prior: None,
    };
    let mut picture;
    let mut demo = Demo;
    #[cfg(target_os = "macos")]
    let (desktop, target, mut live);
    let driver: &mut dyn DesktopDriver = match (image, window) {
        (Some(path), None) if mode == Mode::Preview => {
            picture = Picture(
                fs::read(&path).with_context(|| format!("無法讀取圖片 {}", path.display()))?,
            );
            &mut picture
        }
        #[cfg(target_os = "macos")]
        (None, Some(id)) => {
            crate::desktop::permissions(false)?;
            desktop = crate::desktop::Desktop::new()?;
            target = desktop
                .windows(None)?
                .into_iter()
                .find(|w| w.id == id)
                .with_context(|| format!("找不到視窗 {id}，請重新執行 rustomation windows"))?;
            live = desktop.bind(&target);
            &mut live
        }
        (None, None) => &mut demo,
        _ => bail!("圖片僅可預覽，真實視窗需要 macOS"),
    };
    let mut plan = None;
    let mut completed = 0;
    job.run(
        &Runtime::new()?,
        &cache_dir()?,
        driver,
        |event| match event {
            Progress::Status(s) => eprintln!("{s}"),
            Progress::Plan(p) => plan = Some(p),
            Progress::Clicked(n) => {
                completed = n;
                if !json {
                    eprintln!("已確認 {n} 個點");
                }
            }
        },
    )?;
    let p = plan.context("腳本未回傳計畫")?;
    let f = &p.frame;
    let simulated = mode == Mode::Execute && window.is_none();
    let clicks = if simulated { 0 } else { completed };
    if json {
        let points: Vec<_> = p.points.iter().map(|p| json!({"x":p.x,"y":p.y})).collect();
        println!(
            "{}",
            json!({"window":window,"mode":if mode==Mode::Preview {"preview"} else if simulated {"demo"} else {"run"},
            "label":p.label,"width":f.width,"height":f.height,"anchor":{"x":f.anchor.x,"y":f.anchor.y},
            "points":points,"completed":completed,"clicks":clicks})
        );
    } else {
        println!(
            "{}  {}×{}  {} 個點",
            p.label,
            f.width,
            f.height,
            p.points.len()
        );
        for (i, pt) in p.points.iter().enumerate() {
            println!("{}  {:.1}, {:.1}", i + 1, pt.x, pt.y);
        }
        if simulated {
            println!("模擬 {completed} 次，真實點擊 0 次");
        } else {
            println!("已確認點擊 {clicks} 次");
        }
    }
    Ok(())
}

struct Picture(Vec<u8>);
impl DesktopDriver for Picture {
    #[cfg(target_os = "macos")]
    fn locate(&mut self, label: &str) -> Result<Frame> {
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&self.0))
            .with_guessed_format()?
            .into_dimensions()?;
        let anchor = crate::vision::anchor(&self.0, label, width, height)?;
        Ok(Frame {
            width,
            height,
            anchor,
            #[cfg(feature = "desktop")]
            image: None,
        })
    }
    #[cfg(not(target_os = "macos"))]
    fn locate(&mut self, _: &str) -> Result<Frame> {
        anyhow::bail!("圖片辨識目前需要 macOS")
    }
    fn check_target(&mut self) -> Result<()> {
        anyhow::bail!("圖片只支援預覽")
    }
    fn click(&mut self, _: Point) -> Result<()> {
        anyhow::bail!("圖片只支援預覽")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(line: &str) -> Result<Action, clap::Error> {
        parse(
            std::iter::once("rustomation")
                .chain(line.split_whitespace())
                .map(OsString::from)
                .collect(),
        )
        .map(|cli| cli.command.unwrap())
    }

    #[test]
    fn requires_one_explicit_execution_target() {
        assert!(command("run").is_err());
        assert!(command("run script.rs --window 42 --demo").is_err());
        assert!(command("run script.rs --image anything.png").is_err());
        assert!(matches!(
            command("run script.rs --demo"),
            Ok(Action::Run(RunArgs {
                window: None,
                demo: true,
                ..
            }))
        ));
        assert!(matches!(
            command("run script.wasm --window 42 --json"),
            Ok(Action::Run(RunArgs {
                window: Some(42),
                demo: false,
                ..
            }))
        ));
    }

    #[test]
    fn previews_are_read_only_and_unambiguous() {
        assert!(command("preview --image test.png --window 42").is_err());
        assert!(matches!(
            command("--preview test.png"),
            Ok(Action::Preview {
                image: Some(_),
                window: None,
                ..
            })
        ));
        assert!(matches!(
            command("preview plan.rs --window 42"),
            Ok(Action::Preview {
                window: Some(42),
                ..
            })
        ));
        assert!(matches!(
            command("--demo"),
            Ok(Action::Demo { script: None })
        ));
    }

    #[test]
    fn permission_status_and_settings_are_separate() {
        assert!(matches!(
            command("permissions"),
            Ok(Action::Permissions {
                open: None,
                request: false
            })
        ));
        assert!(matches!(
            command("permissions --open screen-recording"),
            Ok(Action::Permissions {
                open: Some(Pane::ScreenRecording),
                request: false
            })
        ));
        assert!(command("permissions --open accessibility --request").is_err());
    }
}
