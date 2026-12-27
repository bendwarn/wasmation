#[cfg(target_os = "macos")]
use crate::permissions::{Access, Missing, Usage};
use crate::{
    compiler::EXAMPLE,
    run::{Cancel, Job, Mode, Preview, Progress, Source, Target, Window},
    worker::{self, Command, Event},
};
use dioxus::{
    desktop::{Config, LogicalSize, WindowBuilder},
    prelude::*,
};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};
use std::{fs, path::Path, sync::Arc};

pub fn launch() {
    let window = WindowBuilder::new()
        .with_title("Automation")
        .with_inner_size(LogicalSize::new(1270., 800.))
        .with_min_inner_size(LogicalSize::new(960., 630.));
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            Config::new()
                .with_window(window)
                .with_custom_head(format!("<style>{}</style>", include_str!("ui.css"))),
        )
        .launch(App);
}

struct Workspace {
    name: String,
    source: Source,
    dirty: bool,
    windows: Vec<Window>,
    selected: Target,
    query: String,
    listing: bool,
    #[cfg(target_os = "macos")]
    permissions: PermissionPanel,
    task: Option<(Mode, Cancel)>,
    preview: Option<Arc<Preview>>,
    edited_during_run: bool,
    review_required: bool,
    completed: usize,
    message: String,
    error: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            name: "click_beast_grid.rs".into(),
            source: Source::Rust(EXAMPLE.to_owned()),
            dirty: false,
            windows: Vec::new(),
            selected: Target::Demo,
            query: String::new(),
            listing: false,
            #[cfg(target_os = "macos")]
            permissions: PermissionPanel::new(&Source::Rust(EXAMPLE.into())),
            task: None,
            preview: None,
            edited_during_run: false,
            review_required: false,
            completed: 0,
            message: "範例已載入。按「預覽」檢查點位，或直接模擬執行。".into(),
            error: false,
        }
    }
}

impl Workspace {
    fn busy(&self) -> bool {
        self.task.is_some() || self.listing
    }

    fn notify(&mut self, message: impl Into<String>, error: bool) {
        self.message = message.into();
        self.error = error;
    }

    fn operation_error(&mut self, error: anyhow::Error) {
        #[cfg(target_os = "macos")]
        if let Some(missing) = error.downcast_ref::<Missing>() {
            self.permissions.blocked = Some(missing.required);
            self.permissions.granted = missing.granted;
        }
        self.notify(format!("{error:#}"), true);
    }

    fn invalidate(&mut self) {
        self.review_required |= self.preview.is_some();
        self.preview = None;
        self.completed = 0;
    }

    fn edit(&mut self, text: String) {
        self.source = Source::Rust(text);
        #[cfg(target_os = "macos")]
        self.permissions.analyze(&self.source);
        self.dirty = true;
        if self.task.is_some() {
            self.edited_during_run = true;
        } else {
            self.invalidate();
            self.notify(
                if self.review_required {
                    "腳本已修改，請先更新預覽。"
                } else {
                    "腳本已修改，下一次執行會使用目前的內容。"
                },
                false,
            );
        }
    }

    fn select(&mut self, value: &str) {
        if self.busy() {
            return;
        }
        let (selected, message) = match value {
            "demo" => (Target::Demo, "已切換至模擬視窗。"),
            "script" => (
                Target::Script,
                "依 target() 選擇唯一相符的實際視窗。建議先預覽。",
            ),
            _ => {
                let Some(window) = self
                    .windows
                    .iter()
                    .find(|w| Some(w.id) == value.parse().ok())
                else {
                    return;
                };
                (
                    Target::Window(window.clone()),
                    "已選定實際視窗，建議先預覽並確認縮放比例。",
                )
            }
        };
        self.selected = selected;
        #[cfg(target_os = "macos")]
        {
            self.permissions.blocked = None;
        }
        self.invalidate();
        self.notify(message, false);
    }

    fn search(&mut self, query: String) {
        if let Target::Window(w) = &self.selected
            && w.search_score(&query).is_none()
        {
            self.select("demo");
        }
        self.query = query;
    }

    fn begin(&mut self, mode: Mode) -> Option<Command> {
        if self.busy() {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
            self.permissions.blocked = None;
        }
        let target = self.selected.clone();
        // Changes after a preview must never silently authorize a different plan.
        let mode = if self.review_required {
            Mode::Preview
        } else {
            mode
        };
        let cancel = Cancel::default();
        self.task = Some((mode, cancel.clone()));
        self.edited_during_run = false;
        self.completed = 0;
        self.notify("正在準備腳本…", false);
        let prior = self.preview.take();
        self.review_required |= prior.is_some();
        Some(Command::Run {
            job: Job {
                source: self.source.clone(),
                mode,
                cancel,
                prior,
            },
            target,
        })
    }

    fn stop(&mut self) {
        if let Some((_, cancel)) = &self.task {
            cancel.request();
            self.notify("停止中，正在等候目前的操作結束…", false);
        }
    }

    fn receive(&mut self, event: Event) {
        match event {
            Event::Windows(result) => {
                self.listing = false;
                #[cfg(target_os = "macos")]
                {
                    self.permissions.blocked = None;
                }
                match result {
                    Ok(windows) => {
                        if let Target::Window(old) = &self.selected
                            && !windows.contains(old)
                        {
                            self.invalidate();
                            self.selected = Target::Demo;
                        }
                        self.windows = windows;
                        self.notify(
                            format!("找到 {} 個視窗。請從上方選擇目標。", self.windows.len()),
                            false,
                        );
                    }
                    Err(e) => {
                        self.selected = Target::Demo;
                        self.windows.clear();
                        self.invalidate();
                        self.operation_error(e);
                    }
                }
            }
            Event::Update(Progress::Status(text)) => self.notify(text, false),
            Event::Update(Progress::Plan(plan)) => {
                self.preview = Some(plan);
                self.review_required = false;
                self.notify(
                    if matches!(self.task, Some((Mode::Preview, _))) {
                        "正在更新預覽…"
                    } else if self.selected == Target::Demo {
                        "模擬執行中…"
                    } else {
                        "正在操作指定視窗…"
                    },
                    false,
                );
            }
            Event::Update(Progress::Clicked(n)) => self.completed = n,
            Event::Finished(result) => {
                let Some((mode, cancel)) = self.task.take() else {
                    return;
                };
                let n = self.completed;
                let count = self.preview.as_ref().map_or(0, |p| p.points.len());
                match result {
                    Err(_) if cancel.requested() => {
                        self.notify(format!("已停止，已確認 {n} 個點。"), false)
                    }
                    Err(e) => self.operation_error(e),
                    Ok(()) if mode == Mode::Preview => {
                        self.notify(format!("預覽完成，共 {count} 個點，未送出點擊。"), false)
                    }
                    Ok(()) if self.selected == Target::Demo => {
                        self.notify(format!("模擬完成，共 {n} 個點，未操作實際視窗。"), false)
                    }
                    Ok(()) => self.notify(format!("執行完畢，已確認 {n} 個點。"), false),
                }
                if self.edited_during_run {
                    self.invalidate();
                    self.message.push_str("  執行期間的修改會在下次生效。");
                }
            }
        }
    }

    fn can_replace(&self) -> bool {
        !self.dirty
            || MessageDialog::new()
                .set_title("放棄尚未儲存的變更？")
                .set_description("目前的編輯內容會被取代。")
                .set_buttons(MessageButtons::OkCancel)
                .show()
                == MessageDialogResult::Ok
    }

    fn open(&mut self, path: &Path) -> anyhow::Result<()> {
        let source = match path.extension().and_then(|s| s.to_str()) {
            Some("rs") => Source::Rust(fs::read_to_string(path)?),
            Some("wasm") => Source::Component(fs::read(path)?),
            _ => anyhow::bail!("請選擇 .rs 或 .wasm 檔案"),
        };
        self.replace(filename(path), source);
        Ok(())
    }

    fn replace(&mut self, name: String, source: Source) {
        self.invalidate();
        self.name = name;
        self.source = source;
        #[cfg(target_os = "macos")]
        self.permissions.analyze(&self.source);
        self.dirty = false;
        self.notify("腳本已載入。請只執行你信任的程式碼。", false);
    }

    fn save(&mut self) {
        let Source::Rust(text) = &self.source else {
            return;
        };
        if let Some(path) = FileDialog::new()
            .set_file_name(&self.name)
            .add_filter("Rust", &["rs"])
            .save_file()
        {
            match fs::write(&path, text) {
                Ok(()) => {
                    self.name = filename(&path);
                    self.dirty = false;
                    self.notify("腳本已儲存。", false);
                }
                Err(e) => self.notify(format!("無法儲存檔案 · {e}"), true),
            }
        }
    }
}

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[component]
fn App() -> Element {
    let mut state = use_signal(Workspace::default);
    #[cfg(target_os = "macos")]
    dioxus::desktop::use_wry_event_handler(move |event, _| {
        use dioxus::desktop::{WindowEvent, tao::event::Event as AppEvent};
        if matches!(
            event,
            AppEvent::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            }
        ) {
            state.write().recheck_permissions();
        }
    });
    let tx = use_hook(move || {
        let (commands, mut updates) = worker::start();
        spawn(async move {
            while let Some(event) = updates.recv().await {
                state.write().receive(event);
            }
        });
        commands
    });
    use_drop(move || {
        if let Some((_, cancel)) = &state.peek().task {
            cancel.request();
        }
    });
    let send = use_callback(move |command: Command| {
        if tx.send(command).is_err() {
            let mut ws = state.write();
            ws.listing = false;
            ws.task = None;
            ws.notify("背景工作已結束，請重新啟動。", true);
        }
    });
    let list = use_callback(move |_: ()| {
        if state.peek().busy() {
            return;
        }
        state.write().listing = true;
        state.write().notify("正在取得可用視窗…", false);
        send.call(Command::Windows);
    });
    let start = use_callback(move |mode: Mode| {
        let command = state.write().begin(mode);
        if let Some(c) = command {
            send.call(c);
        }
    });

    let ws = state.read();
    let busy = ws.busy();
    let demo = ws.selected == Target::Demo;
    let selection = match &ws.selected {
        Target::Demo => "demo".to_string(),
        Target::Script => "script".to_string(),
        Target::Window(w) => w.id.to_string(),
    };
    let mut matches = ws
        .windows
        .iter()
        .filter_map(|w| Some((w.search_score(&ws.query)?, w)))
        .collect::<Vec<_>>();
    matches.sort_by_key(|(score, _)| *score);
    let binary = matches!(ws.source, Source::Component(_));
    let count = ws.preview.as_ref().map_or(0, |p| p.points.len());
    let progress = (100 * ws.completed).checked_div(count).unwrap_or_default();
    let running = ws.task.is_some();
    let status = if ws.error {
        "操作中止"
    } else if busy {
        "處理中"
    } else {
        "就緒"
    };
    rsx! {
        main {
            header {
                div { class:"brand",
                    span { class:"logo", "▶" }
                    "Automation"
                }
                div { class:"targets",
                    if !ws.windows.is_empty() {
                        input { r#type:"search", "aria-label":"搜尋視窗", placeholder:"搜尋視窗", disabled:busy,
                            value:"{ws.query}", oninput:move |e|state.write().search(e.value()) }
                    }
                    select { "aria-label":"目標視窗", disabled:busy, value:"{selection}",
                        onchange:move|e|state.write().select(&e.value()),
                        option { value:"demo", "模擬視窗" }
                        option { value:"script", "依腳本選窗 · 實際視窗" }
                        for (_,w) in matches {
                            option { key:"{w.id}", value:"{w.id}", "{w.app} · {w.title} (#{w.id})" }
                        }
                    }
                    button { disabled:busy, title:"檢查權限並列出視窗", onclick:move |_|list.call(()), "重新整理" }
                }
                div { class:"actions",
                    button { disabled:busy, onclick:move |_|start.call(Mode::Preview), if ws.review_required {"更新預覽"} else {"預覽"} }
                    if running {
                        button { class:"stop", disabled:ws.task.as_ref().is_some_and(|(_,c)|c.requested()),
                            onclick:move |_|state.write().stop(), "■　停止" }
                    } else {
                        button { class:"primary", disabled:busy || ws.review_required, onclick:move |_|start.call(Mode::Execute),
                            if demo {"▶　模擬執行"} else {"▶　執行點擊"}
                        }
                    }
                }
            }
            {permission_panel(state, busy)}
            div { class:"panels",
                section { class:"editor",
                    div { class:"bar",
                        span { class:"filetag", if binary {"W"} else {"RS"} }
                        strong { "{ws.name}" if ws.dirty {" •"} }
                        button { disabled:busy, onclick:move |_|{
                            if let Some(path)=FileDialog::new().add_filter("腳本",&["rs","wasm"]).pick_file() {
                                let mut ws=state.write();
                                if ws.can_replace() && let Err(e)=ws.open(&path) {ws.notify(format!("無法開啟 · {e}"), true);}
                            }
                        }, "開啟" }
                        button { disabled:busy || binary, onclick:move |_|state.write().save(), "另存" }
                        button { disabled:busy, onclick:move |_|{
                            let mut ws=state.write();
                            if ws.can_replace() {ws.replace("click_beast_grid.rs".into(),Source::Rust(EXAMPLE.into()));}
                        }, "範例" }
                    }
                    match &ws.source {
                        Source::Rust(text)=>{
                            let lines=text.split('\n').count().max(18);
                            let numbers=(1..=lines).map(|i|i.to_string()).collect::<Vec<_>>().join("\n");
                            rsx! {
                                div { class:"code",
                                    pre { "{numbers}" }
                                    textarea {
                                        "aria-label":"Rust 腳本", spellcheck:"false", wrap:"off", autocapitalize:"off",
                                        rows:"{lines}", value:"{text}", oninput:move |e|state.write().edit(e.value())
                                    }
                                }
                            }
                        }
                        Source::Component(bytes)=>rsx! {
                            div { class:"binary", strong {"WebAssembly 元件"} p {"{bytes.len()} bytes · 唯讀"} "預覽或執行時會檢查 WIT 介面。" }
                        }
                    }
                    div { class:"meta",
                        if binary {"WASM 元件"} else {"Rust　→　wasm32-wasip2"}
                        span { if ws.edited_during_run && running {"修改將於下次生效"} else {"click-script　0.1.0"} }
                    }
                }
                section { class:"preview",
                    div { class:"bar", strong {"點位預覽"}
                        span { class:if demo {"badge"} else {"badge live"}, if demo {"模擬視窗"} else {"實際視窗"} }
                    }
                    div { class:"stage",
                        {board(demo,ws.preview.as_deref(),ws.completed)}
                    }
                    div { class:"details",
                        if let Some(p)=ws.preview.as_deref(){
                            if let Some(w) = &p.window {
                                div { class:"target-label", "{w.app} · {w.title} (#{w.id})" }
                            }
                            div { class:"facts", strong {"定位「{p.label}」"}
                                span {"{p.frame.width} × {p.frame.height} px"}
                            }
                            div { class:"steps",
                                for (i,pt) in p.points.iter().enumerate(){
                                    span { class:if i<ws.completed {"done"} else {""},
                                        b {"{i+1}"} {format!("{:.0}, {:.0}",pt.x,pt.y)}
                                    }
                                }
                            }
                        } else if demo {
                            strong {"模擬環境"}
                            p {"此畫面提供「武器」定位文字。執行時只會標示點位，不會移動游標或點擊其他 App。"}
                        } else if let Target::Window(w) = &ws.selected {
                            strong {"可複製到 Rust 腳本的視窗條件"}
                            pre { class:"target-code", {w.rust_target()} }
                            p {"標題可縮短成固定片段。選「依腳本選窗」後按預覽檢查。"}
                        } else {
                            strong {"依腳本選擇實際視窗"}
                            p {"按「預覽」檢查 target()。只有一個符合條件的視窗時才能執行。若要產生條件，按「重新整理」後選擇實際視窗。"}
                        }
                    }
                }
            }
            footer { class:if ws.error {"error"} else {""}, role:"status",
                b { "{status}" } span { class:"message", "{ws.message}" }
                if count>0 {
                    div { class:"meter", div { style:"width: {progress}%" } }
                    code {"{ws.completed} / {count}"}
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
struct PermissionPanel {
    usage: Option<Usage>,
    granted: Access,
    // An actual denied operation takes precedence over a source estimate.
    blocked: Option<Access>,
}

#[cfg(target_os = "macos")]
impl PermissionPanel {
    fn new(source: &Source) -> Self {
        Self {
            usage: Usage::inspect(source).ok(),
            granted: Access::current(),
            blocked: None,
        }
    }

    fn analyze(&mut self, source: &Source) {
        self.usage = Usage::inspect(source).ok();
        self.blocked = None;
    }

    fn required(&self) -> Access {
        self.blocked
            .or_else(|| self.usage.map(|usage| usage.live(Mode::Execute)))
            .unwrap_or_default()
    }
}

#[cfg(target_os = "macos")]
impl Workspace {
    fn recheck_permissions(&mut self) {
        self.update_grants(Access::current());
    }

    fn update_grants(&mut self, granted: Access) {
        self.permissions.granted = granted;
        if let Some(required) = self.permissions.blocked
            && required.missing(self.permissions.granted) == Access::default()
        {
            self.permissions.blocked = None;
            self.notify("權限已更新。請重新整理視窗或再次預覽。", false);
        }
    }
}

#[cfg(target_os = "macos")]
fn permission_panel(mut state: Signal<Workspace>, busy: bool) -> Element {
    let ws = state.read();
    let panel = &ws.permissions;
    let required = panel.required();
    let missing = required.missing(panel.granted);
    let note = match (panel.blocked, panel.usage) {
        (Some(Access::WINDOWS), _) => "讀取視窗標題或預覽畫面只需螢幕錄製",
        (Some(_), _) => "讀取畫面並操作指定視窗",
        (_, None) => "Rust 語法尚未完整，完成後會自動更新",
        (_, Some(u)) if !u.anchor || !u.plan => "尚未辨識完整的 anchor_text() 和 plan()",
        _ if matches!(ws.source, Source::Component(_)) => "依 click-script 介面估算，載入時驗證",
        _ => "預覽需擷取畫面，執行點擊另需輔助使用",
    };
    rsx! {
        div { class:"permission-panel", role:"group", "aria-label":"腳本權限",
            div { class:"permission-note",
                strong {"實際視窗權限"}
                if ws.selected == Target::Demo { span { class:"local-note", "模擬免授權" } }
                span {"{note}"}
            }
            for permission in required.items() {
                if missing.items().any(|p| p == permission) {
                    button {
                        key:"{permission.key()}", class:"grant", disabled:busy,
                        title:permission.reason(),
                        onclick:move |_| {
                            if let Err(e) = permission.open() {
                                state.write().notify(format!("{e:#}"),true);
                            }
                        },
                        "{permission.name()} ↗"
                    }
                } else {
                    span { key:"{permission.key()}", class:"granted", title:permission.reason(), "✓ {permission.name()}" }
                }
            }
            if required != Access::default() {
                button { class:"recheck", disabled:busy, onclick:move |_|state.write().recheck_permissions(), "重新檢查" }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn permission_panel(_: Signal<Workspace>, _: bool) -> Element {
    rsx! { div {} }
}

fn position(x: f64, y: f64, w: u32, h: u32) -> String {
    format!("left:{}%;top:{}%", x * 100. / w as f64, y * 100. / h as f64)
}

fn board(demo: bool, preview: Option<&Preview>, completed: usize) -> Element {
    if !demo && preview.is_none() {
        return rsx! { div { class:"empty", "等待預覽" } };
    }
    let (w, h) = preview.map_or((2880, 1800), |p| (p.frame.width, p.frame.height));
    let aspect = format!(
        "aspect-ratio: {w}/{h};width: min(100%, {}cqh)",
        100. * w as f64 / h as f64
    );
    rsx! {
        div { class:"shot", style:aspect,
            if demo {
                div { class:"mock",
                    strong { style:position(300.,200.,w,h), "武器" }
                    for i in 0..18 {
                        div { class:"slot", style:position(240.+(i%6) as f64*249.,445.+(i/6) as f64*249.,w,h),
                            svg {view_box:"0 0 32 32", path {d:"M23 4L29 3L28 9L15 22L18 25L16 27L12 23L7 28L4 25L9 20L5 16L7 14L10 17Z"}}
                        }
                    }
                    div { class:"specimen",
                        svg {view_box:"0 0 32 32", path {d:"M23 4L29 3L28 9L15 22L18 25L16 27L12 23L7 28L4 25L9 20L5 16L7 14L10 17Z"}}
                    }
                    div { class:"legend", "裝備欄" span {"6 × 3"} }
                }
            } else if let Some(url)=preview.and_then(|p|p.frame.image.as_ref()) {
                img { src:"{url}", alt:"操作前的視窗快照" }
            }
            if let Some(plan)=preview {
                for (i,pt) in plan.points.iter().enumerate() {
                    div { class:if i<completed {"mark done"} else {"mark"},
                        title:format!("{} · {:.1}, {:.1}",i+1,pt.x,pt.y), style:position(pt.x,pt.y,w,h), "{i+1}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::Point;
    use crate::run::{Demo, DesktopDriver};

    fn plan() -> Event {
        Event::Update(Progress::Plan(Arc::new(Preview {
            window: None,
            frame: Demo.locate("武器").unwrap(),
            points: vec![Point { x: 240., y: 445. }],
            label: "武器".into(),
        })))
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn permission_links_follow_edits_grants_and_actual_errors() {
        let mut ws = Workspace::default();
        ws.update_grants(Access::default());
        assert_eq!(ws.permissions.required(), Access::live(Mode::Execute));
        ws.edit("fn anchor_text() {}".into());
        assert_eq!(ws.permissions.required(), Access::WINDOWS);
        ws.edit("fn plan( ".into());
        assert_eq!(ws.permissions.required(), Access::default());
        ws.edit(EXAMPLE.into());
        let denied = Access::WINDOWS.check(Access::default()).unwrap_err();
        ws.receive(Event::Windows(Err(denied)));
        assert_eq!(ws.permissions.required(), Access::WINDOWS);
        ws.update_grants(Access::WINDOWS);
        assert!(!ws.error && ws.permissions.blocked.is_none());
        let missing = ws.permissions.required().missing(ws.permissions.granted);
        assert_eq!(
            missing.items().collect::<Vec<_>>(),
            vec![crate::permissions::Permission::Accessibility]
        );
        ws.update_grants(Access::live(Mode::Execute));
        assert_eq!(
            ws.permissions.required().missing(ws.permissions.granted),
            Access::default()
        );
        ws.receive(Event::Windows(Err(anyhow::anyhow!(
            "unrelated driver error"
        ))));
        assert!(ws.permissions.blocked.is_none());
    }

    #[test]
    fn editor_only_changes_the_next_run() {
        let mut ws = Workspace::default();
        let Some(Command::Run { job, target }) = ws.begin(Mode::Execute) else {
            panic!()
        };
        assert_eq!(target, Target::Demo);
        assert!(ws.begin(Mode::Execute).is_none());
        ws.edit("new code".into());
        assert!(matches!(job.source,Source::Rust(ref s) if s==EXAMPLE));
        ws.receive(plan());
        ws.stop();
        assert!(job.cancel.requested());
        ws.receive(Event::Finished(Err(anyhow::anyhow!("stopped"))));
        assert!(!ws.busy() && ws.preview.is_none());
        let Some(Command::Run { job, .. }) = ws.begin(Mode::Execute) else {
            panic!()
        };
        assert!(matches!(job.source,Source::Rust(ref s) if s=="new code"));
        assert!(job.mode == Mode::Preview);
    }

    #[test]
    fn script_selection_is_explicit_and_distinct_from_search() {
        let mut ws = Workspace::default();
        ws.search("brv".into());
        assert_eq!(ws.selected, Target::Demo);
        ws.select("script");
        assert!(matches!(
            ws.begin(Mode::Preview),
            Some(Command::Run {
                target: Target::Script,
                ..
            })
        ));
    }

    #[test]
    fn refresh_preserves_window_identity_and_never_falls_back_to_another_app() {
        let mut ws = Workspace::default();
        let old = Window {
            pid: 1,
            id: 42,
            title: "first".into(),
            app: "Example".into(),
            bundle_id: None,
            bounds: [0., 0., 800., 600.],
        };
        let other = Window {
            id: 47,
            ..old.clone()
        };
        ws.receive(Event::Windows(Ok(vec![old.clone()])));
        ws.select("42");
        ws.begin(Mode::Preview);
        ws.receive(plan());
        ws.receive(Event::Finished(Ok(())));
        ws.receive(Event::Windows(Ok(vec![other.clone(), old.clone()])));
        assert_eq!(ws.selected, Target::Window(old));
        assert!(ws.preview.is_some());
        ws.receive(Event::Windows(Ok(vec![other])));
        assert_eq!(ws.selected, Target::Demo);
        assert!(ws.preview.is_none());
        assert!(ws.review_required);
    }
}
