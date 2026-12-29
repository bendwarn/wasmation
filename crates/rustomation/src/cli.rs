#[cfg(target_os = "macos")]
use crate::permissions::{Access, Permission as Pane, Usage};
use crate::{
    cache_dir, compiler,
    planner::{Action as ScriptAction, Point, Runtime},
    run::{Cancel, DesktopDriver, Frame, Job, Mode, Progress, Source},
};
use anyhow::{Context, Result, bail, ensure};
#[cfg(not(feature = "desktop"))]
use clap::CommandFactory;
use clap::{Args, Parser, Subcommand};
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
    /// 管理背景服務。stop 只中止工作，shutdown 結束閒置服務
    Service {
        #[arg(value_parser=["start","status","stop","shutdown"], default_value="status")]
        command: String,
    },
    /// 用名稱或 Bundle ID 模糊搜尋應用程式
    Apps {
        #[arg(default_value = "")]
        query: String,
    },
    /// 用應用程式、Bundle ID 或標題模糊搜尋視窗
    Windows(WindowArgs),
    /// 檢查 macOS 權限，提供腳本時估算實際視窗所需權限
    Permissions {
        /// Rust 腳本或 WASM 操作元件，僅分析、不操作視窗
        #[arg(conflicts_with_all = ["open", "request"])]
        script: Option<PathBuf>,
        /// 僅預覽實際視窗
        #[arg(long, requires = "script")]
        preview: bool,
        #[arg(long, value_enum, conflicts_with = "request")]
        open: Option<Pane>,
        /// 開啟 CuaDriver.app 官方授權引導
        #[arg(long)]
        request: bool,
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
    #[cfg(feature = "desktop")]
    /// 開啟 Dioxus 桌面介面
    Gui,
}

#[derive(Args)]
struct WindowArgs {
    #[arg(default_value = "")]
    query: String,
    /// 只顯示此視窗
    #[arg(long)]
    id: Option<u64>,
    /// 由唯一結果產生可貼進 .rs 的 target()，不執行
    #[arg(long, conflicts_with = "json")]
    rust: bool,
}

#[derive(Args)]
struct RunArgs {
    /// 要執行的 .rs 或 .wasm
    script: PathBuf,
    /// 依照 windows 列出的 ID 對該視窗實際操作
    #[arg(long, value_name = "ID")]
    window: Option<u64>,
}

#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, clap::ValueEnum)]
enum Pane {
    Accessibility,
    ScreenRecording,
}

fn parse(mut args: Vec<OsString>) -> std::result::Result<Cli, clap::Error> {
    // Compatibility with the first desktop build's flag-only diagnostics.
    if args.get(1).is_some_and(|arg| arg == "--preview") {
        args[1] = "preview".into();
        if args.len() > 2 && args[2] != "--json" {
            args.insert(2, "--image".into());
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
        #[cfg(target_os = "macos")]
        Some(Action::Service { command }) => {
            let status = crate::client::service(&command)?;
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
        Some(Action::Apps { query }) => apps(&query, json),
        Some(Action::Windows(args)) => windows(args, json),
        Some(Action::Permissions {
            script,
            preview,
            open,
            request,
        }) => permissions(script.as_deref(), preview, open, request, json),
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
fn apps(query: &str, json: bool) -> Result<()> {
    let mut hits = crate::client::apps()?
        .into_iter()
        .filter_map(|app| {
            let score = crate::selector::score(
                query,
                &[&app.name, app.bundle_id.as_deref().unwrap_or_default()],
            )?;
            Some((score, app))
        })
        .collect::<Vec<_>>();
    hits.sort_by_key(|(score, _)| *score);
    if json {
        let rows: Vec<_> = hits
            .iter()
            .map(|(_, a)| json!({"app":a.name,"bundle_id":a.bundle_id,"running":a.running}))
            .collect();
        println!("{}", json!(rows));
    } else {
        println!("APP\tBUNDLE_ID");
        for (_, a) in hits {
            println!(
                "{}\t{}",
                printable(&a.name),
                printable(a.bundle_id.as_deref().unwrap_or("-"))
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn printable(s: &str) -> String {
    s.replace(char::is_control, " ")
}

#[cfg(target_os = "macos")]
fn windows(args: WindowArgs, json: bool) -> Result<()> {
    let list = crate::client::windows()?;
    let mut hits = list
        .iter()
        .filter(|w| args.id.is_none_or(|id| w.id == id))
        .filter_map(|w| Some((w.search_score(&args.query)?, w)))
        .collect::<Vec<_>>();
    hits.sort_by_key(|(score, _)| *score);
    let matches = hits.into_iter().map(|(_, w)| w);
    if args.rust {
        println!("{}", crate::selector::unique(matches)?.rust_target());
    } else if json {
        let rows: Vec<_> = matches
            .map(|w| json!({"id":w.id,"pid":w.pid,"app":w.app,"bundle_id":w.bundle_id,"title":w.title,"bounds":w.bounds}))
            .collect();
        println!("{}", json!(rows));
    } else {
        println!("ID\tPID\tAPP\tBUNDLE_ID\tTITLE");
        for w in matches {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                w.id,
                w.pid,
                printable(&w.app),
                printable(w.bundle_id.as_deref().unwrap_or("-")),
                printable(&w.title)
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn permissions(
    script: Option<&Path>,
    preview: bool,
    open: Option<Pane>,
    request: bool,
    json: bool,
) -> Result<()> {
    if let Some(path) = script {
        let src = source(path)?;
        if let Source::Component(bytes) = &src {
            Runtime::with_cache(&cache_dir()?)?.validate_interface(bytes)?;
        }
        let usage = Usage::inspect(&src)?;
        let operation = if preview { "preview" } else { "run" };
        let required = usage.live(if preview {
            Mode::Preview
        } else {
            Mode::Execute
        });
        let missing = required.missing(crate::client::access(false)?);
        let complete = usage.plan;
        if json {
            let keys = |set: Access| set.items().map(Pane::key).collect::<Vec<_>>();
            println!(
                "{}",
                json!({"mode":operation, "required":keys(required),
                "missing":keys(missing), "callbacks_detected":complete})
            );
        } else {
            if !complete {
                println!("尚未辨識 plan()，以下僅列出可推斷的需求。");
            }
            println!(
                "{}",
                if preview {
                    "實際視窗預覽"
                } else {
                    "實際視窗執行"
                }
            );
            for p in required.items() {
                let status = if missing.items().any(|m| m == p) {
                    "未允許"
                } else {
                    "已允許"
                };
                println!("{}　{status}　{}", p.name(), p.reason());
            }
            for p in missing.items() {
                println!(
                    "rustomation permissions --open {}",
                    p.key().replace('_', "-")
                );
            }
        }
        return Ok(());
    }
    if let Some(pane) = open {
        pane.open()?;
    }
    let status = if request {
        let status = crate::client::access(true)?;
        Access::live(Mode::Execute).check(status)?;
        status
    } else {
        crate::client::access(false)?
    };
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
fn apps(_: &str, _: bool) -> Result<()> {
    bail!("查詢應用程式需要 macOS")
}
#[cfg(not(target_os = "macos"))]
fn windows(_: WindowArgs, _: bool) -> Result<()> {
    bail!("視窗操作需要 macOS")
}
#[cfg(not(target_os = "macos"))]
fn permissions(_: Option<&Path>, _: bool, _: Option<Pane>, _: bool, _: bool) -> Result<()> {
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
            Access::live(mode).check(crate::client::access(false)?)?;
            let windows = crate::client::windows()?;
            let target = match window {
                Some(id) => windows
                    .iter()
                    .find(|w| w.id == id)
                    .with_context(|| format!("找不到視窗 {id}，請重新執行 rustomation windows"))?,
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
                gui: false,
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
                ScriptAction::PressKey(key) => json!({"kind":"press_key","key":key}),
                ScriptAction::TypeText(text) => {
                    json!({"kind":"type_text","characters":text.chars().count()})
                }
            })
            .collect();
        println!(
            "{}",
            json!({"window":window,"mode":if mode==Mode::Preview {"preview"} else {"run"},
            "label":p.label,"width":f.width,"height":f.height,
            "anchor":(!p.label.is_empty()).then_some(f.anchor),
            "actions":actions,"points":points,"completed":completed,"clicks":clicks})
        );
    } else {
        let label = if p.label.is_empty() {
            "純鍵盤"
        } else {
            &p.label
        };
        println!("{label}  {}×{}  {} 步", f.width, f.height, p.actions.len());
        for (i, action) in p.actions.iter().enumerate() {
            println!("{}  {}", i + 1, action.description());
        }
        println!("已派送 {completed} 步，包含 {clicks} 次點擊");
    }
    Ok(())
}

struct Picture(Vec<u8>);
impl DesktopDriver for Picture {
    #[cfg(target_os = "macos")]
    fn locate(&mut self, label: &str, cancel: &Cancel) -> Result<Frame> {
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&self.0))
            .with_guessed_format()?
            .into_dimensions()?;
        let anchor = if label.is_empty() {
            Point { x: 0., y: 0. }
        } else {
            crate::vision::anchor(&self.0, label, width, height, cancel)?
        };
        Ok(Frame {
            width,
            height,
            anchor,
            image: None,
        })
    }
    #[cfg(not(target_os = "macos"))]
    fn locate(&mut self, _: &str, _: &Cancel) -> Result<Frame> {
        anyhow::bail!("圖片辨識目前需要 macOS")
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
        assert!(matches!(command("apps brv"),Ok(Action::Apps {query}) if query == "brv"));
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
    fn permission_status_and_settings_are_separate() {
        assert!(matches!(
            command("permissions"),
            Ok(Action::Permissions {
                open: None,
                request: false,
                ..
            })
        ));
        assert!(matches!(
            command("permissions --open screen-recording"),
            Ok(Action::Permissions {
                open: Some(Pane::ScreenRecording),
                request: false,
                ..
            })
        ));
        assert!(command("permissions --open accessibility --request").is_err());
        assert!(command("permissions script.rs --request").is_err());
        assert!(command("permissions script.rs --open screen-recording").is_err());
        assert!(command("permissions --demo").is_err());
        assert!(command("permissions a.wasm --preview").is_ok());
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
