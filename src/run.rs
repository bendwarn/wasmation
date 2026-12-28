//! One run owns one immutable script, one window and one cancellation flag.
use crate::{
    compiler,
    input::validate,
    planner::{Action, Point, Runtime, Script},
};
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Default)]
/// 一次執行共用的停止旗標。複製後仍指向同一旗標。
pub struct Cancel(Arc<AtomicU8>);
impl Cancel {
    const PENDING: u8 = 0;
    const DETACHED: u8 = 1;
    const CANCELLED: u8 = 2;

    // Closing the editor cancels a pending build but does not cancel a job
    // handed to the service. An explicit Stop always wins.
    pub fn hand_off(&self) -> Result<()> {
        self.0
            .compare_exchange(
                Self::PENDING,
                Self::DETACHED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| anyhow::anyhow!("工作已停止或已送出"))?;
        Ok(())
    }
    pub fn client_closed(&self) {
        let _ = self.0.compare_exchange(
            Self::PENDING,
            Self::CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    pub fn request(&self) {
        self.0.store(Self::CANCELLED, Ordering::Release);
    }
    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::CANCELLED
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.requested(), "任務已停止");
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
/// 一次執行所綁定的視窗身分、標題與範圍。
pub struct Window {
    pub pid: u32,
    pub id: u64,
    pub title: String,
    pub app: String,
    pub bundle_id: Option<String>,
    pub bounds: [f64; 4],
}
#[cfg(feature = "desktop")]
#[derive(Clone, Debug, PartialEq)]
/// 由腳本查詢唯一符合的視窗，或在編輯器中明確指定。
pub enum Target {
    Script,
    Window(Window),
}

#[derive(Clone)]
/// 任務啟動時固定的 Rust 原始碼或 WASM 元件內容。
pub enum Source {
    Rust(String),
    Component(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
/// 預覽只計算操作，執行模式才會提交計畫。
pub enum Mode {
    Preview,
    Execute,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
/// 以像素表示的截圖尺寸和定位點。純鍵盤腳本省略定位時使用原點。
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub anchor: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl Frame {
    fn aligned(&self, other: &Self) -> bool {
        self.width == other.width && self.height == other.height && close(self.anchor, other.anchor)
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
/// 綁定目標和畫面尺寸的完整計畫。序列化時包含實際輸入文字，請勿直接寫入日誌。
pub struct Preview {
    pub window: Option<Window>,
    pub frame: Frame,
    #[serde(alias = "points", deserialize_with = "crate::input::decode_actions")]
    /// 按派送順序排列，點擊、按鍵與文字各算一步。
    pub actions: Vec<Action>,
    pub label: String,
}

impl Preview {
    /// 比對重新規劃的結果。座標各軸容許 1 像素差異，文字和按鍵必須完全相同。
    pub fn matches(&self, other: &Self) -> bool {
        self.window == other.window
            && self.label == other.label
            && self.frame.aligned(&other.frame)
            && self.actions.len() == other.actions.len()
            && self
                .actions
                .iter()
                .zip(&other.actions)
                .all(|(a, b)| match (a, b) {
                    (Action::Click(a), Action::Click(b)) => close(*a, *b),
                    (Action::PressKey(a), Action::PressKey(b))
                    | (Action::TypeText(a), Action::TypeText(b)) => a == b,
                    _ => false,
                })
    }
}
fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0
}

/// 供宿主預覽、提交及派送操作的介面。未實作鍵盤功能的驅動會拒絕鍵盤操作。
pub trait DesktopDriver {
    fn window(&self) -> Option<&Window> {
        None
    }
    fn locate(&mut self, label: &str) -> Result<Frame>;
    fn user_input_active(&self) -> bool {
        false
    }
    fn check_target(&mut self) -> Result<()>;
    fn click(&mut self, point: Point) -> Result<()>;
    /// 向綁定視窗送出單一按鍵或快捷鍵，無法安全派送時回傳錯誤。
    fn press_key(&mut self, _: &str) -> Result<()> {
        anyhow::bail!("此模式不支援按鍵")
    }
    /// 向綁定視窗輸入 Unicode 文字，避免在回報中包含實際文字。
    fn type_text(&mut self, _: &str) -> Result<()> {
        anyhow::bail!("此模式不支援文字輸入")
    }
    fn submit(
        &mut self,
        plan: &Preview,
        cancel: &Cancel,
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        cancel.dispatch_actions(plan, self, report)
    }
}

/// 程序內的進度事件。用戶端可用 [`Progress::Plan`] 顯示完整步驟。
pub enum Progress {
    Status(String),
    Plan(Arc<Preview>),
    Dispatching,
    /// 已派送的累計步數，接收端 App 可能尚未套用操作。
    Sent(usize),
}

/// 一次腳本預覽或執行。先 [`Job::prepare`]，選窗後再 [`Job::run_prepared`]。
pub struct Job {
    pub source: Source,
    pub mode: Mode,
    pub cancel: Cancel,
    pub prior: Option<Arc<Preview>>,
}

impl Job {
    /// 需要時編譯原始碼，再載入新實例。失敗時不會沿用舊元件。
    pub fn prepare(
        &self,
        rt: &Runtime,
        cache: &Path,
        mut report: impl FnMut(Progress),
    ) -> Result<Script> {
        self.cancel.check()?;
        let script = match &self.source {
            Source::Rust(source) => {
                report(Progress::Status(
                    "準備 Rust 腳本，首次編譯可能需要幾分鐘".into(),
                ));
                let artifact = compiler::build(cache, source, &self.cancel)?;
                self.cancel.check()?;
                report(Progress::Status(
                    if artifact.cached {
                        "載入快取元件"
                    } else {
                        "編譯完成，驗證元件"
                    }
                    .into(),
                ));
                let s = rt.load(&artifact.bytes)?;
                artifact.remember()?;
                s
            }
            Source::Component(bytes) => rt.load(bytes)?,
        };
        self.cancel.check()?;
        Ok(script)
    }

    /// 檢查視窗、定位與整批操作。執行計畫和既有預覽不符時只更新預覽。
    pub fn run_prepared(
        &self,
        mut script: Script,
        driver: &mut dyn DesktopDriver,
        mut report: impl FnMut(Progress),
    ) -> Result<()> {
        self.cancel.check()?;
        let window = driver.window().cloned();
        ensure!(
            self.mode == Mode::Preview || window.is_some(),
            "執行操作需要指定實際視窗"
        );
        if let (Some(w), Some(rule)) = (&window, &script.target) {
            ensure!(rule.matches(w), "指定視窗不符合腳本的 target()，已停止");
        }
        let label = script.anchor()?;
        report(Progress::Status(if label.is_empty() {
            "讀取鍵盤目標視窗".into()
        } else {
            format!("定位「{label}」")
        }));
        let frame = driver.locate(&label)?;
        self.cancel.check()?;
        let actions = script.plan(frame.anchor, frame.width, frame.height)?;
        validate(&actions, frame.width, frame.height, &label)?;
        let plan = Arc::new(Preview {
            window,
            frame,
            actions,
            label,
        });
        self.dispatch(plan, driver, &mut report)
    }

    fn dispatch(
        &self,
        plan: Arc<Preview>,
        driver: &mut dyn DesktopDriver,
        report: &mut impl FnMut(Progress),
    ) -> Result<()> {
        self.cancel.check()?;
        let changed = self
            .prior
            .as_ref()
            .is_some_and(|prior| !prior.matches(&plan));
        report(Progress::Plan(plan.clone()));
        if self.mode == Mode::Preview {
            return Ok(());
        }
        ensure!(!changed, "定位或操作已變更，已更新預覽，未送出操作");
        report(Progress::Dispatching);
        self.cancel.check()?;
        driver.submit(&plan, &self.cancel, report)
    }
}

impl Cancel {
    /// The service never trusts a client-supplied plan or its old frame.
    pub fn execute_live(
        &self,
        plan: &Preview,
        driver: &mut dyn DesktopDriver,
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        self.check()?;
        ensure!(
            plan.window.is_some() && plan.window.as_ref() == driver.window(),
            "未綁定目標視窗"
        );
        validate(
            &plan.actions,
            plan.frame.width,
            plan.frame.height,
            &plan.label,
        )?;
        let fresh = driver.locate(&plan.label)?;
        ensure!(plan.frame.aligned(&fresh), "送出前定位已改變，請重新預覽");
        self.dispatch_actions(plan, driver, report)
    }

    fn dispatch_actions(
        &self,
        plan: &Preview,
        driver: &mut (impl DesktopDriver + ?Sized),
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        for (index, action) in plan.actions.iter().enumerate() {
            self.await_input_gap(plan, driver, report)?;
            match action {
                Action::Click(point) => driver.click(*point),
                Action::PressKey(key) => driver.press_key(key),
                Action::TypeText(text) => driver.type_text(text),
            }
            .with_context(|| format!("第 {} 步未能確認，已停止，不會重試", index + 1))?;
            report(Progress::Sent(index + 1));
        }
        Ok(())
    }

    // A pause gives the user time to change tabs or scroll the content. Do
    // not send a queued point until both the window and anchor still match.
    fn await_input_gap(
        &self,
        plan: &Preview,
        driver: &mut (impl DesktopDriver + ?Sized),
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        let mut waiting = false;
        loop {
            self.check()?;
            if driver.user_input_active() {
                if !waiting {
                    report(Progress::Status(
                        "背景執行中，等候鍵盤與滑鼠操作暫停…".into(),
                    ));
                    waiting = true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            if waiting {
                let fresh = driver.locate(&plan.label)?;
                ensure!(
                    plan.frame.aligned(&fresh),
                    "等待期間畫面定位已變更，請重新預覽"
                );
            }
            driver.check_target()?;
            self.check()?;
            if !driver.user_input_active() {
                if waiting {
                    report(Progress::Status("已重新核對視窗，繼續背景執行。".into()));
                }
                return self.check();
            }
        }
    }
}

#[cfg(test)]
pub fn test_frame() -> Frame {
    Frame {
        width: 2880,
        height: 1800,
        anchor: Point { x: 300., y: 200. },
        image: None,
    }
}

#[cfg(test)]
mod tests;
