#[cfg(target_os = "macos")]
use crate::permissions::{Access, Permission, Usage};
use crate::{
    cache_dir, compiler,
    planner::{Action as ScriptAction, Point, Runtime},
    run::{Anchor, Cancel, DesktopDriver, Frame, Job, Mode, Progress, Source},
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, CommandFactory, Parser, Subcommand};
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
    about = "編譯 Rust 自動化腳本，預覽或操作指定的 macOS 視窗"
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
    #[cfg(target_os = "macos")]
    /// 安裝或管理背景服務
    Service {
        #[command(subcommand)]
        command: Option<ServiceCommand>,
    },
    /// 由唯一符合的視窗產生 Rust 腳本的 target()
    Windows(WindowArgs),
    /// 檢查 Rust 或 WASM 腳本所需的 macOS 權限
    Permissions {
        /// Rust 腳本或 WASM 操作元件，僅分析、不操作視窗
        script: PathBuf,
        /// 僅預覽實際視窗
        #[arg(long)]
        preview: bool,
    },
    /// 編譯 .rs，驗證 WIT 後輸出 .wasm
    Build {
        script: PathBuf,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    #[cfg(target_os = "macos")]
    /// 顯示 Vision OCR 使用中和支援的語言
    OcrLanguages,
    #[cfg(target_os = "macos")]
    /// 驗證並設定 Vision OCR 語言
    OcrSetup {
        /// 完整語言清單，以逗號分隔。省略時互動選擇
        #[arg(value_delimiter = ',')]
        languages: Vec<String>,
    },
    /// 預覽視窗或本機圖片的滑鼠與鍵盤步驟，不送出輸入
    Preview {
        /// .rs 或 .wasm，省略時預覽內建的鍵盤範例
        script: Option<PathBuf>,
        #[arg(long, conflicts_with = "window")]
        image: Option<PathBuf>,
        #[arg(long, value_name = "ID")]
        window: Option<u64>,
    },
    /// 在背景操作腳本 target() 唯一相符的視窗或指定的 --window
    Run(RunArgs),
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
enum ServiceCommand {
    /// 安裝背景服務並登記目前的 CLI
    Install {
        /// 備份並取代已安裝的背景服務
        #[arg(long)]
        update: bool,
    },
    /// 啟動背景服務
    Start,
    /// 顯示目前的工作狀態（預設）
    Status,
    /// 中止目前工作
    Stop,
    /// 結束閒置服務
    Shutdown,
}

#[derive(Args)]
struct WindowArgs {
    #[arg(default_value = "")]
    query: String,
    /// 使用指定視窗 ID
    #[arg(long)]
    id: Option<u64>,
    /// 由唯一結果產生可貼進 .rs 的 target()，不執行
    #[arg(long, required = true)]
    rust: bool,
}

#[derive(Args)]
struct RunArgs {
    /// 要執行的 .rs 或 .wasm
    script: PathBuf,
    /// 使用 cua-driver call list_windows 取得的視窗 ID
    #[arg(long, value_name = "ID")]
    window: Option<u64>,
}

fn parse(mut args: Vec<OsString>) -> std::result::Result<Cli, clap::Error> {
    // Compatibility with the original flag-only preview.
    if args.get(1).is_some_and(|arg| arg == "--preview") {
        args[1] = "preview".into();
        if args.len() > 2 && args[2] != "--json" {
            args.insert(2, "--image".into());
        }
    }
    let cli = Cli::try_parse_from(args)?;
    if cli.json && matches!(cli.command, Some(Action::Windows(_))) {
        return Err(Cli::command().error(
            clap::error::ErrorKind::ArgumentConflict,
            "windows --rust 輸出 Rust 程式碼，請移除 --json",
        ));
    }
    Ok(cli)
}

pub fn run() -> Result<()> {
    let cli = parse(std::env::args_os().collect()).unwrap_or_else(|e| e.exit());
    let json = cli.json;
    match cli.command {
        None if json => bail!("請指定子命令，例如 rustomation preview --json"),
        None => {
            Cli::command().print_help()?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        Some(Action::Service { command }) => {
            let command = match command.unwrap_or(ServiceCommand::Status) {
                ServiceCommand::Install { update } => {
                    return crate::client::install_service(update, json);
                }
                ServiceCommand::Start => "start",
                ServiceCommand::Status => "status",
                ServiceCommand::Stop => "stop",
                ServiceCommand::Shutdown => "shutdown",
            };
            let status = crate::client::service(command)?;
            if json {
                println!("{}", json!(status));
            } else if command == "stop" || command == "shutdown" {
                println!("{}", status.message);
            } else {
                println!(
                    "Rustomation Service · {} · {}/{} {}",
                    if status.running {
                        "執行中"
                    } else {
                        "閒置"
                    },
                    status.completed,
                    status.total,
                    status.message
                );
            }
            Ok(())
        }
        Some(Action::Windows(args)) => window_target(args),
        Some(Action::Permissions { script, preview }) => permissions(&script, preview, json),
        Some(Action::Build { script, output }) => build(&script, output, json),
        #[cfg(target_os = "macos")]
        Some(Action::OcrLanguages) => ocr_languages(json),
        #[cfg(target_os = "macos")]
        Some(Action::OcrSetup { languages }) => crate::vision::settings::setup(&languages, json),
        Some(Action::Preview {
            script,
            image,
            window,
        }) => {
            let source = match script {
                Some(path) => source(&path)?,
                None => Source::Rust(compiler::EXAMPLE.into()),
            };
            execute(Mode::Preview, source, image, window, json)
        }
        Some(Action::Run(args)) => execute(
            Mode::Execute,
            source(&args.script)?,
            None,
            args.window,
            json,
        ),
    }
}

#[cfg(target_os = "macos")]
fn ocr_languages(json: bool) -> Result<()> {
    let status = crate::vision::settings::language_status()?;
    if json {
        println!("{}", serde_json::to_string(&status)?);
    } else {
        println!("Apple Vision OCR · revision {}", status.vision_revision);
        println!("目前使用　{}", status.configured_languages.join(", "));
        println!("Vision 支援　{}", status.supported_languages.join(", "));
    }
    Ok(())
}

fn source(path: &Path) -> Result<Source> {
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
    let Source::Rust(text) = source(path)? else {
        bail!("build 需要 .rs 腳本")
    };
    let cache = cache_dir()?;
    let artifact = compiler::build(&cache, &text, &Cancel::default())?;
    Runtime::with_cache(&cache)?.load(&artifact.bytes)?;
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
fn printable(s: &str) -> String {
    s.replace(char::is_control, " ")
}

#[cfg(target_os = "macos")]
fn window_target(args: WindowArgs) -> Result<()> {
    let list = crate::client::windows()?;
    let matches = list
        .iter()
        .filter(|w| args.id.is_none_or(|id| w.id == id))
        .filter(|w| w.search_score(&args.query).is_some());
    println!("{}", crate::selector::unique(matches)?.rust_target());
    Ok(())
}

#[cfg(target_os = "macos")]
fn permissions(path: &Path, preview: bool, json: bool) -> Result<()> {
    let src = source(path)?;
    if let Source::Component(bytes) = &src {
        Runtime::with_cache(&cache_dir()?)?.validate_interface(bytes)?;
    }
    let usage = Usage::inspect(&src)?;
    let (operation, mode, heading) = if preview {
        ("preview", Mode::Preview, "實際視窗預覽")
    } else {
        ("run", Mode::Execute, "實際視窗執行")
    };
    let required = usage.live(mode);
    let missing = required.missing(crate::client::access()?);
    if json {
        let keys = |set: Access| set.items().map(Permission::key).collect::<Vec<_>>();
        println!(
            "{}",
            json!({"mode":operation, "required":keys(required),
                "missing":keys(missing), "callbacks_detected":usage.plan})
        );
    } else {
        if !usage.plan {
            println!("尚未辨識 plan()，以下僅列出可推斷的需求。");
        }
        println!("{heading}");
        for permission in required.items() {
            let status = if missing.items().any(|item| item == permission) {
                "未允許"
            } else {
                "已允許"
            };
            println!("{}　{status}　{}", permission.name(), permission.reason());
        }
        if missing != Access::default() {
            println!("cua-driver permissions grant");
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn window_target(_: WindowArgs) -> Result<()> {
    bail!("視窗操作需要 macOS")
}

#[cfg(not(target_os = "macos"))]
fn permissions(_: &Path, _: bool, _: bool) -> Result<()> {
    bail!("系統權限需要 macOS")
}

fn execute(
    mode: Mode,
    source: Source,
    image: Option<PathBuf>,
    window: Option<u64>,
    json: bool,
) -> Result<()> {
    let job = Job {
        source,
        mode,
        cancel: Cancel::default(),
        prior: None,
    };
    let cache = cache_dir()?;
    let prepared = job.prepare(&Runtime::with_cache(&cache)?, &cache, |event| {
        if let Progress::Status(s) = event {
            eprintln!("{s}");
        }
    })?;
    let mut picture;
    #[cfg(target_os = "macos")]
    let mut live;
    let driver: &mut dyn DesktopDriver = if let Some(path) = image {
        ensure!(mode == Mode::Preview, "圖片只支援預覽");
        picture =
            Picture(fs::read(&path).with_context(|| format!("無法讀取圖片 {}", path.display()))?);
        &mut picture
    } else {
        ensure!(
            window.is_some() || prepared.target.is_some(),
            "腳本未宣告 target()，請指定 --window ID"
        );
        #[cfg(target_os = "macos")]
        {
            let windows = crate::client::windows()?;
            let target = match window {
                Some(id) => windows.iter().find(|w| w.id == id).with_context(|| {
                    format!("找不到視窗 {id}，請重新執行 cua-driver call list_windows")
                })?,
                None => prepared
                    .target
                    .as_ref()
                    .context("缺少 target()")?
                    .resolve(&windows)?,
            }
            .clone();
            eprintln!(
                "目標視窗 #{} · {} · {}",
                target.id,
                printable(&target.app),
                printable(&target.title)
            );
            live = crate::client::Remote {
                window: target,
                mode,
            };
            &mut live
        }
        #[cfg(not(target_os = "macos"))]
        bail!("真實視窗需要 macOS")
    };
    let window = driver.window().map(|w| w.id);
    let mut plan = None;
    let mut completed = 0;
    job.run_prepared(prepared, driver, |event| match event {
        Progress::Status(s) => eprintln!("{s}"),
        Progress::Plan(p) => plan = Some(p),
        Progress::Dispatching => eprintln!("背景執行中，按 Ctrl+C 可停止"),
        Progress::Sent(n) => {
            completed = n;
            if !json {
                eprintln!("已派送 {n} 步");
            }
        }
    })?;
    let p = plan.context("腳本未回傳計畫")?;
    let f = &p.frame;
    let description = p.anchor()?.label();

    let clicks = p
        .actions
        .iter()
        .take(completed)
        .filter_map(ScriptAction::point)
        .count();
    if json {
        let points: Vec<_> = p.actions.iter().filter_map(ScriptAction::point).collect();
        let actions: Vec<_> = p
            .actions
            .iter()
            .map(|action| match action {
                ScriptAction::Click(pt) => json!({"kind":"click","x":pt.x,"y":pt.y}),
                ScriptAction::DoubleClick(pt) => json!({"kind":"double_click","x":pt.x,"y":pt.y}),
                ScriptAction::PressKey(key) => json!({"kind":"press_key","key":key}),
                ScriptAction::TypeText(text) => {
                    json!({"kind":"type_text","characters":text.chars().count()})
                }
                ScriptAction::Scroll(scroll) => json!({
                    "kind":"scroll", "at":scroll.at, "direction":scroll.direction.as_str(), "amount":scroll.amount,
                }),
                ScriptAction::Drag(drag) => json!({"kind":"drag","from":drag.start,"to":drag.end}),
                ScriptAction::SetValue(edit) => json!({
                    "kind":"set_value","element":edit.element,"characters":edit.value.chars().count(),
                }),
            })
            .collect();
        println!(
            "{}",
            json!({"window":window,"mode":if mode==Mode::Preview {"preview"} else {"run"},
            "label":description,"width":f.width,"height":f.height,
            "anchor":(!description.is_empty()).then_some(f.anchor),
            "actions":actions,"points":points,"completed":completed,"clicks":clicks})
        );
    } else {
        let label = if description.is_empty() {
            "視窗操作"
        } else {
            description
        };
        println!("{label}  {}×{}  {} 步", f.width, f.height, p.actions.len());
        for (i, action) in p.actions.iter().enumerate() {
            println!("{}  {}", i + 1, action.description());
        }
        println!("已派送 {completed} 步，包含 {clicks} 個點擊步驟");
    }
    Ok(())
}

struct Picture(Vec<u8>);
impl DesktopDriver for Picture {
    fn locate(&mut self, locator: Anchor<'_>, cancel: &Cancel) -> Result<Frame> {
        let reader =
            image::ImageReader::new(std::io::Cursor::new(&self.0)).with_guessed_format()?;
        let (width, height, anchor) = match locator {
            Anchor::Image(reference) => {
                let image = reader.decode()?;
                (
                    image.width(),
                    image.height(),
                    reference.locate(&image, cancel)?,
                )
            }
            #[cfg(target_os = "macos")]
            Anchor::Text(label) => {
                let (width, height) = reader.into_dimensions()?;
                let anchor = if label.is_empty() {
                    Point { x: 0., y: 0. }
                } else {
                    crate::vision::anchor(&self.0, label, width, height, cancel)?
                };
                (width, height, anchor)
            }
            #[cfg(not(target_os = "macos"))]
            Anchor::Text(_) => bail!("文字定位目前需要 macOS"),
        };
        Ok(Frame {
            width,
            height,
            anchor,
            image: None,
        })
    }
    fn check_target(&mut self) -> Result<()> {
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
    fn runs_require_a_script() {
        assert!(command("run").is_err());
        assert!(command("run --window 42").is_err());
        assert!(matches!(
            command("run script.rs"),
            Ok(Action::Run(RunArgs { window: None, .. }))
        ));
        assert!(command("run script.rs --image anything.png").is_err());
        assert!(matches!(
            command("run script.wasm --window 42 --json"),
            Ok(Action::Run(RunArgs {
                window: Some(42),
                ..
            }))
        ));
    }

    #[test]
    fn removed_execution_flags_cannot_fall_through_to_real_clicks() {
        for line in [
            "gui",
            "demo",
            "--demo",
            "run --demo",
            "run script.rs --demo",
            "preview --demo",
            "permissions a.rs --demo",
        ] {
            assert!(command(line).is_err(), "{line}");
        }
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
    }

    #[test]
    fn discovery_is_separate_from_execution() {
        assert!(command("apps brv").is_err());
        assert!(command("windows").is_err());
        assert!(command("windows --id 42").is_err());
        assert!(command("windows --id 42 --json").is_err());
        assert!(matches!(
            command("windows --id 42 --rust"),
            Ok(Action::Windows(WindowArgs {
                id: Some(42),
                rust: true,
                ..
            }))
        ));
        assert!(command("windows --rust --json").is_err());
        assert!(command("run --rust").is_err());
        assert!(command("preview --demo --window 42").is_err());
        assert!(command("preview --demo --image x.png").is_err());
    }

    #[test]
    fn permission_checks_require_a_script() {
        assert!(command("permissions").is_err());
        assert!(command("permissions --preview").is_err());
        assert!(command("permissions --request").is_err());
        assert!(command("permissions --open screen-recording").is_err());
        assert!(matches!(
            command("permissions script.rs"),
            Ok(Action::Permissions { preview: false, .. })
        ));
        assert!(matches!(
            command("permissions a.wasm --preview"),
            Ok(Action::Permissions { preview: true, .. })
        ));
        assert!(command("permissions script.rs --request").is_err());
        assert!(command("permissions script.rs --open screen-recording").is_err());
        assert!(command("permissions --demo").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ocr_languages_can_output_json() {
        let cli = parse(
            ["rustomation", "ocr-languages", "--json"]
                .map(OsString::from)
                .to_vec(),
        )
        .unwrap();
        assert!(matches!(cli.command, Some(Action::OcrLanguages)));
        assert!(cli.json);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ocr_setup_accepts_the_complete_ordered_list() {
        assert!(matches!(
            command("ocr-setup zh-Hant,ja-JP"),
            Ok(Action::OcrSetup { languages }) if languages == ["zh-Hant", "ja-JP"]
        ));
        assert!(matches!(
            command("ocr-setup"),
            Ok(Action::OcrSetup { languages }) if languages.is_empty()
        ));
        assert!(command("ocr-setup --add ja-JP").is_err());
        assert!(command("ocr-setup --remove en-US").is_err());
        assert!(command("ocr-models").is_err());
    }
}
