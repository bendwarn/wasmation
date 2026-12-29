#[cfg(target_os = "macos")]
use crate::permissions::{Access, Missing, Usage};
use crate::{
    compiler::EXAMPLE,
    run::{Cancel, Job, Mode, Preview, Progress, Source, Target, Window},
    worker::{self, Command, Event},
};
#[cfg(target_os = "macos")]
use dioxus::desktop::tao::platform::macos::WindowExtMacOS;
use dioxus::{
    desktop::{Config, LogicalSize, WindowBuilder},
    prelude::*,
};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};
use std::{fs, path::Path, sync::Arc};

pub fn launch() {
    let window = WindowBuilder::new()
        .with_title("Rustomation")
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

const EXAMPLE_NAME: &str = "example.rs";

struct Workspace {
    name: String,
    source: Source,
    dirty: bool,
    windows: Vec<Window>,
    selected: Option<Target>,
    query: String,
    listing: bool,
    #[cfg(target_os = "macos")]
    permissions: PermissionPanel,
    task: Option<(Mode, Cancel)>,
    preview: Option<Arc<Preview>>,
    minimize_on_run: bool,
    edited_during_run: bool,
    review_required: bool,
    completed: usize,
    message: String,
    error: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            name: EXAMPLE_NAME.into(),
            source: Source::Rust(EXAMPLE.to_owned()),
            dirty: false,
            windows: Vec::new(),
            selected: Some(Target::Script),
            query: String::new(),
            listing: false,
            #[cfg(target_os = "macos")]
            permissions: PermissionPanel::new(&Source::Rust(EXAMPLE.into())),
            task: None,
            preview: None,
            minimize_on_run: true,
            edited_during_run: false,
            review_required: false,
            completed: 0,
            message: "已載入鍵盤範例。選擇測試視窗後按「預覽」。".into(),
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
        self.selected = Some(selected);
        #[cfg(target_os = "macos")]
        {
            self.permissions.blocked = None;
        }
        self.invalidate();
        self.notify(message, false);
    }

    fn search(&mut self, query: String) {
        if let Some(Target::Window(w)) = &self.selected
            && w.search_score(&query).is_none()
        {
            self.selected = None;
            self.invalidate();
            self.notify("請重新選擇目標視窗。", false);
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
        let target = self.selected.clone()?;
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
            #[cfg(target_os = "macos")]
            Event::Permissions(result) => match result {
                Ok(access) => self.update_grants(access),
                Err(e) => {
                    self.permissions.granted = Access::default();
                    self.operation_error(e);
                }
            },
            Event::Windows(result) => {
                self.listing = false;
                #[cfg(target_os = "macos")]
                {
                    self.permissions.blocked = None;
                }
                match result {
                    Ok(windows) => {
                        if let Some(Target::Window(old)) = &self.selected
                            && !windows.contains(old)
                        {
                            self.invalidate();
                            self.selected = None;
                        }
                        self.windows = windows;
                        self.notify(
                            format!("找到 {} 個視窗。請從上方選擇目標。", self.windows.len()),
                            false,
                        );
                    }
                    Err(e) => {
                        if matches!(self.selected, Some(Target::Window(_))) {
                            self.selected = None;
                        }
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
                    } else {
                        "正在操作指定視窗…"
                    },
                    false,
                );
            }
            Event::Update(Progress::Dispatching) => {
                self.notify(
                    "背景執行中，服務接手後關閉視窗仍會繼續。按「停止」可取消後續操作。",
                    false,
                );
            }
            Event::Update(Progress::Sent(n)) => self.completed = n,
            Event::Finished(result) => {
                let Some((mode, cancel)) = self.task.take() else {
                    return;
                };
                let n = self.completed;
                let count = self.preview.as_ref().map_or(0, |p| p.actions.len());
                match result {
                    Err(_) if cancel.requested() => {
                        self.notify(format!("已停止，已派送 {n} 步。"), false)
                    }
                    Err(e) => self.operation_error(e),
                    Ok(()) if mode == Mode::Preview => {
                        self.notify(format!("預覽完成，共 {count} 步，未送出操作。"), false)
                    }
                    Ok(()) => self.notify(format!("執行完畢，已派送 {n} 步。"), false),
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

#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq)]
struct DockUpdate {
    minimize: bool,
    badge: Option<String>,
}

#[cfg(target_os = "macos")]
impl Workspace {
    // A plan can still be rejected as stale. Minimize only once dispatch
    // is approved, and never bring the window back over another application.
    fn dock_update(&self, event: &Event, focused: bool) -> Option<DockUpdate> {
        let (Mode::Execute, cancel) = self.task.as_ref()? else {
            return None;
        };
        let count = self.preview.as_ref()?.actions.len();
        let minimize = matches!(event, Event::Update(Progress::Dispatching))
            && self.minimize_on_run
            && focused
            && !cancel.requested();
        let badge = match event {
            Event::Update(Progress::Dispatching) if !cancel.requested() => {
                Some(format!("0/{count}"))
            }
            Event::Update(Progress::Sent(n)) => Some(format!("{n}/{count}")),
            Event::Finished(_) if focused || cancel.requested() => None,
            Event::Finished(result) => Some(if result.is_ok() { "✓" } else { "!" }.into()),
            _ => return None,
        };
        Some(DockUpdate { minimize, badge })
    }
}

#[component]
fn App() -> Element {
    let mut state = use_signal(Workspace::default);
    #[cfg(target_os = "macos")]
    let window = dioxus::desktop::use_window();
    #[cfg(target_os = "macos")]
    let focus_window = window.clone();
    let tx = use_hook(move || {
        let (commands, mut updates) = worker::start();
        #[cfg(target_os = "macos")]
        let _ = commands.send(Command::Permissions { request: false });
        spawn(async move {
            while let Some(event) = updates.recv().await {
                #[cfg(target_os = "macos")]
                let dock = state.peek().dock_update(&event, window.is_focused());
                state.write().receive(event);
                #[cfg(target_os = "macos")]
                if let Some(update) = dock {
                    window.set_badge_label(update.badge);
                    if update.minimize {
                        window.set_minimized(true);
                    }
                }
            }
        });
        commands
    });
    use_drop(move || {
        if let Some((_, cancel)) = &state.peek().task {
            cancel.client_closed();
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
    let permissions = use_callback(move |request: bool| {
        #[cfg(target_os = "macos")]
        send.call(Command::Permissions { request });
        #[cfg(not(target_os = "macos"))]
        let _ = request;
    });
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
            if state.peek().task.is_none() {
                focus_window.set_badge_label(None);
            }
            permissions.call(false);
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
    let no_target = ws.selected.is_none();
    let selection = match &ws.selected {
        None => String::new(),
        Some(Target::Script) => "script".to_string(),
        Some(Target::Window(w)) => w.id.to_string(),
    };
    let mut matches = ws
        .windows
        .iter()
        .filter_map(|w| Some((w.search_score(&ws.query)?, w)))
        .collect::<Vec<_>>();
    matches.sort_by_key(|(score, _)| *score);
    let binary = matches!(ws.source, Source::Component(_));
    let count = ws.preview.as_ref().map_or(0, |p| p.actions.len());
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
                    "Rustomation"
                }
                div { class:"targets",
                    if !ws.windows.is_empty() {
                        input { r#type:"search", "aria-label":"搜尋視窗", placeholder:"搜尋視窗", disabled:busy,
                            value:"{ws.query}", oninput:move |e|state.write().search(e.value()) }
                    }
                    select { "aria-label":"目標視窗", disabled:busy, value:"{selection}",
                        onchange:move|e|state.write().select(&e.value()),
                        if no_target { option { value:"", disabled:true, "請重新選擇視窗" } }
                        option { value:"script", "依腳本選窗 · target()" }
                        for (_,w) in matches {
                            option { key:"{w.id}", value:"{w.id}", "{w.app} · {w.title} (#{w.id})" }
                        }
                    }
                    button { disabled:busy, title:"檢查權限並列出視窗", onclick:move |_|list.call(()), "重新整理" }
                }
                div { class:"actions",
                    label { class:"minimize", title:"通過檢查後縮小 Rustomation，點 Dock 圖示可回來停止。請讓目標視窗保持開啟。",
                        input { r#type:"checkbox", checked:ws.minimize_on_run, disabled:busy,
                            onchange:move |e| state.write().minimize_on_run=e.checked() }
                        "執行時縮小"
                    }
                    button { disabled:busy || no_target, onclick:move |_|start.call(Mode::Preview), if ws.review_required {"更新預覽"} else {"預覽"} }
                    if running {
                        button { class:"stop", disabled:ws.task.as_ref().is_some_and(|(_,c)|c.requested()),
                            onclick:move |_|state.write().stop(), "■　停止" }
                    } else {
                        button { class:"primary", disabled:busy || no_target || ws.review_required, onclick:move |_|start.call(Mode::Execute),
                            title:"在背景對指定視窗送出實際操作，不移動系統游標",
                            "▶　背景執行"
                        }
                    }
                }
            }
            {permission_panel(state, busy, permissions)}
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
                            if ws.can_replace() {ws.replace(EXAMPLE_NAME.into(),Source::Rust(EXAMPLE.into()));}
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
                        span { if ws.edited_during_run && running {"修改將於下次生效"} else {"input-script　0.1.0"} }
                    }
                }
                section { class:"preview",
                    div { class:"bar", strong {"操作預覽"}
                        span { class:"badge live", "實際視窗" }
                    }
                    div { class:"stage",
                        {board(ws.preview.as_deref(),ws.completed)}
                    }
                    div { class:"details",
                        if let Some(p)=ws.preview.as_deref(){
                            if let Some(w) = &p.window {
                                div { class:"target-label", "{w.app} · {w.title} (#{w.id})" }
                            }
                            div { class:"facts", strong { if p.label.is_empty() {"純鍵盤 · 請確認輸入焦點"} else {"定位「{p.label}」"} }
                                span {"{p.frame.width} × {p.frame.height} px"}
                            }
                            div { class:"steps",
                                for (i,action) in p.actions.iter().enumerate(){
                                    span { class:if i<ws.completed {"done"} else {""},
                                        b {"{i+1}"} {action.description()}
                                    }
                                }
                            }
                        } else if no_target {
                            strong {"請重新選擇視窗"}
                            p {"原視窗已失效或不符合搜尋條件，已停止操作。"}
                        } else if let Some(Target::Window(w)) = &ws.selected {
                            strong {"可複製到 Rust 腳本的視窗條件"}
                            pre { class:"target-code", {w.rust_target()} }
                            p {"標題可縮短成固定片段。選「依腳本選窗」後按預覽檢查。"}
                        } else if matches!(&ws.source, Source::Rust(text) if text == EXAMPLE) {
                            strong {"鍵盤範例"}
                            p {"按「重新整理」並選擇測試視窗。先聚焦空白文字欄位，再預覽操作。"}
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
            granted: Access::default(),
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
fn permission_panel(
    mut state: Signal<Workspace>,
    busy: bool,
    permissions: Callback<bool>,
) -> Element {
    let ws = state.read();
    let panel = &ws.permissions;
    let required = panel.required();
    let missing = required.missing(panel.granted);
    let note = match (panel.blocked, panel.usage) {
        (Some(Access::WINDOWS), _) => "讀取視窗標題或預覽畫面只需螢幕錄製",
        (Some(_), _) => "讀取畫面並操作指定視窗",
        (_, None) => "Rust 語法尚未完整，完成後會自動更新",
        (_, Some(u)) if !u.plan => "尚未辨識 plan()",
        _ if matches!(ws.source, Source::Component(_)) => "依 WASM 介面估算，載入時驗證",
        _ => "預覽需擷取畫面，鍵盤與點擊另需輔助使用",
    };
    rsx! {
        div { class:"permission-panel", role:"group", "aria-label":"腳本權限",
            div { class:"permission-note",
                strong {"CuaDriver.app 權限"}
                span {"{note}"}
                if missing != Access::default() {
                    span { class:"grant-hint", "請在系統設定中為 CuaDriver.app 開啟權限。" }
                }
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
            if missing != Access::default() {
                button { class:"grant", disabled:busy, onclick:move |_|permissions.call(true), "開啟授權引導" }
            }
            if required != Access::default() {
                button { class:"recheck", disabled:busy, onclick:move |_|permissions.call(false), "重新檢查" }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn permission_panel(_: Signal<Workspace>, _: bool, _: Callback<bool>) -> Element {
    rsx! { div {} }
}

fn position(x: f64, y: f64, w: u32, h: u32) -> String {
    format!("left:{}%;top:{}%", x * 100. / w as f64, y * 100. / h as f64)
}

fn board(preview: Option<&Preview>, completed: usize) -> Element {
    let Some(plan) = preview else {
        return rsx! { div { class:"empty",
            svg { view_box:"0 0 48 48", fill:"none", stroke:"currentColor", stroke_width:"2", stroke_linecap:"round",
                rect { x:"4", y:"7", width:"40", height:"32", rx:"5" }
                path { d:"M4 16H44 M10 11.5H11 M15 11.5H16 M20 11.5H21 M24 21V34 M17.5 27.5H30.5" }
            }
            strong {"等待視窗預覽"}
            span {"按「預覽」擷取畫面並檢查操作順序"}
        }};
    };
    let (w, h) = (plan.frame.width, plan.frame.height);
    let aspect = format!(
        "aspect-ratio: {w}/{h};width: min(100%, {}cqh)",
        100. * w as f64 / h as f64
    );
    rsx! {
        div { class:"shot", style:aspect,
            if let Some(url) = plan.frame.image.as_ref() {
                img { src:"{url}", alt:"操作前的視窗快照" }
            }
            for (i,pt) in plan.actions.iter().enumerate().filter_map(|(i,a)|a.point().map(|p|(i,p))) {
                div { class:if i<completed {"mark done"} else {"mark"},
                    title:format!("{} · {:.1}, {:.1}",i+1,pt.x,pt.y), style:position(pt.x,pt.y,w,h), "{i+1}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::Point;

    fn plan() -> Event {
        Event::Update(Progress::Plan(Arc::new(Preview {
            window: None,
            frame: crate::run::Frame {
                width: 2880,
                height: 1800,
                anchor: Point { x: 300., y: 200. },
                image: None,
            },
            actions: vec![crate::planner::Action::Click(Point { x: 240., y: 445. })],
            label: "搜尋".into(),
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
        assert_eq!(target, Target::Script);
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

    #[cfg(target_os = "macos")]
    #[test]
    fn minimize_only_after_approved_dispatch_and_never_restore_focus() {
        let mut ws = Workspace::default();
        ws.begin(Mode::Preview);
        ws.receive(plan());
        let start = Event::Update(Progress::Dispatching);
        assert_eq!(ws.dock_update(&start, true), None);
        ws.receive(Event::Finished(Ok(())));
        ws.begin(Mode::Execute);
        assert_eq!(ws.dock_update(&plan(), true), None);
        ws.receive(plan());
        let update = ws.dock_update(&start, true).unwrap();
        assert!(update.minimize);
        assert_eq!(update.badge.as_deref(), Some("0/1"));
        assert!(!ws.dock_update(&start, false).unwrap().minimize);
        ws.minimize_on_run = false;
        assert!(!ws.dock_update(&start, true).unwrap().minimize);
        let done = Event::Finished(Ok(()));
        assert_eq!(
            ws.dock_update(&done, false).unwrap(),
            DockUpdate {
                minimize: false,
                badge: Some("✓".into()),
            }
        );
        assert!(ws.dock_update(&done, true).unwrap().badge.is_none());
        ws.stop();
        assert_eq!(ws.dock_update(&start, true), None);
    }

    #[test]
    fn script_selection_is_explicit_and_distinct_from_search() {
        let mut ws = Workspace::default();
        ws.search("brv".into());
        assert_eq!(ws.selected, Some(Target::Script));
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
        assert_eq!(ws.selected, Some(Target::Window(old)));
        assert!(ws.preview.is_some());
        ws.receive(Event::Windows(Ok(vec![other])));
        assert_eq!(ws.selected, None);
        assert!(ws.begin(Mode::Execute).is_none());
        assert!(ws.preview.is_none());
        assert!(ws.review_required);
    }
}
