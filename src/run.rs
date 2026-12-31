//! One run owns one immutable script, one window and one cancellation flag.
use crate::{
    anchor_image::AnchorImage,
    compiler,
    input::validate,
    planner::{Action, Point, Runtime, Script},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{GenericImageView, ImageFormat, RgbaImage};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Default)]
/// 一次執行共用的停止旗標。複製後仍指向同一旗標。
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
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
/// 以像素表示的截圖尺寸和定位點。腳本省略定位時使用原點。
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

    fn check_after_wait(&self, fresh: &Self, reference: &Self, anchor: Anchor<'_>) -> Result<()> {
        ensure!(
            self.width == fresh.width && self.height == fresh.height,
            "等待期間截圖尺寸已變更（{} × {} → {} × {} px），請重新預覽",
            self.width,
            self.height,
            fresh.width,
            fresh.height
        );

        let dx = fresh.anchor.x - self.anchor.x;
        let dy = fresh.anchor.y - self.anchor.y;
        let label = anchor.label();
        // Only the resume check can corroborate a small locator discrepancy
        // with pixels from the service's original, validated capture.
        const MAX_JITTER: f64 = 4.0;
        ensure!(
            close(self.anchor, fresh.anchor)
                || (matches!(anchor, Anchor::Text(_))
                    && dx.abs() <= MAX_JITTER
                    && dy.abs() <= MAX_JITTER
                    && reference.anchor_pixels_match(fresh)),
            "等待期間無法確認定位「{label}」仍在原處（水平 {dx:+.1}、垂直 {dy:+.1} px），請重新預覽"
        );
        Ok(())
    }

    fn anchor_pixels_match(&self, fresh: &Self) -> bool {
        // Compare at fixed screenshot coordinates. Searching nearby would
        // accept a moving label. Include the pixels surrounding its center.
        let x = self.anchor.x.round() as u32;
        let y = self.anchor.y.round() as u32;
        let left = x.saturating_sub(24);
        let top = y.saturating_sub(16);
        let right = x.saturating_add(24).min(self.width);
        let bottom = y.saturating_add(16).min(self.height);
        let crop = |frame: &Self| -> Option<RgbaImage> {
            let data = frame
                .image
                .as_deref()?
                .strip_prefix("data:image/png;base64,")?;
            let png = STANDARD.decode(data).ok()?;
            let image = image::load_from_memory_with_format(&png, ImageFormat::Png).ok()?;
            if image.dimensions() != (frame.width, frame.height) || left >= right || top >= bottom {
                return None;
            }
            Some(
                image
                    .crop_imm(left, top, right - left, bottom - top)
                    .into_rgba8(),
            )
        };
        let Some(before) = crop(self) else {
            return false;
        };
        // A flat patch cannot corroborate the position of the label.
        before
            .pixels()
            .any(|pixel| *pixel != *before.get_pixel(0, 0))
            && crop(fresh).as_ref() == Some(&before)
    }
}

/// The source of a screenshot anchor. An empty text label omits positioning.
#[derive(Clone, Copy)]
pub enum Anchor<'a> {
    Text(&'a str),
    Image(&'a AnchorImage),
}

impl<'a> Anchor<'a> {
    pub fn new(label: &'a str, image: Option<&'a AnchorImage>) -> Result<Self> {
        if let Some(image) = image {
            ensure!(
                label.is_empty(),
                "請擇一提供 anchor_text() 或 anchor_image()"
            );
            return Ok(Self::Image(image));
        }
        ensure!(
            label.is_empty() || (!label.trim().is_empty() && label.len() <= 256),
            "定位文字無效"
        );
        Ok(Self::Text(label))
    }

    pub fn label(self) -> &'a str {
        match self {
            Self::Text(label) => label,
            Self::Image(_) => "參考圖",
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
/// 綁定目標和畫面尺寸的完整計畫。序列化時包含參考圖及輸入文字，請勿直接寫入日誌。
pub struct Preview {
    pub window: Option<Window>,
    pub frame: Frame,
    #[serde(alias = "points", deserialize_with = "crate::input::decode_actions")]
    /// 按派送順序排列，每個動作各算一步。
    pub actions: Vec<Action>,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_image: Option<AnchorImage>,
}

impl Preview {
    pub fn anchor(&self) -> Result<Anchor<'_>> {
        Anchor::new(&self.label, self.anchor_image.as_ref())
    }

    /// 比對重新規劃的結果。座標各軸容許 1 像素差異，文字和按鍵必須完全相同。
    pub fn matches(&self, other: &Self) -> bool {
        self.window == other.window
            && self.label == other.label
            && self.anchor_image == other.anchor_image
            && self.frame.aligned(&other.frame)
            && self.actions.len() == other.actions.len()
            && self
                .actions
                .iter()
                .zip(&other.actions)
                .all(|(a, b)| match (a, b) {
                    (Action::Click(a), Action::Click(b))
                    | (Action::DoubleClick(a), Action::DoubleClick(b)) => close(*a, *b),
                    (Action::PressKey(a), Action::PressKey(b))
                    | (Action::TypeText(a), Action::TypeText(b)) => a == b,
                    (Action::Scroll(a), Action::Scroll(b)) => {
                        close(a.at, b.at)
                            && a.direction.as_str() == b.direction.as_str()
                            && a.amount == b.amount
                    }
                    (Action::Drag(a), Action::Drag(b)) => {
                        close(a.start, b.start) && close(a.end, b.end)
                    }
                    (Action::SetValue(a), Action::SetValue(b)) => {
                        a.element == b.element && a.value == b.value
                    }
                    _ => false,
                })
    }
}
fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0
}

/// 供 CLI 與背景服務定位、預覽、提交及派送操作的介面。
/// 未實作鍵盤功能的驅動會拒絕鍵盤操作。
pub trait DesktopDriver {
    fn window(&self) -> Option<&Window> {
        None
    }
    fn locate(&mut self, anchor: Anchor<'_>, cancel: &Cancel) -> Result<Frame>;
    fn user_input_active(&self) -> bool {
        false
    }
    fn check_target(&mut self) -> Result<()>;
    /// Dispatch one action after checking cancellation at the sending boundary.
    fn dispatch_action(&mut self, _: &Action, _: &Cancel) -> Result<()> {
        anyhow::bail!("此模式不支援派送操作")
    }
    fn submit(
        &mut self,
        plan: &Preview,
        cancel: &Cancel,
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        cancel.dispatch_actions(plan, &plan.frame, self, report)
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
        let anchor_image = script.anchor_image()?;
        let locator = Anchor::new(&label, anchor_image.as_ref())?;
        let description = locator.label();
        report(Progress::Status(if description.is_empty() {
            "讀取目標視窗".into()
        } else {
            format!("定位「{description}」")
        }));
        let frame = driver.locate(locator, &self.cancel)?;
        self.cancel.check()?;
        let actions = script.plan(frame.anchor, frame.width, frame.height)?;
        validate(&actions, frame.width, frame.height, !description.is_empty())?;
        let plan = Arc::new(Preview {
            window,
            frame,
            actions,
            label,
            anchor_image,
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
        let anchor = plan.anchor()?;
        validate(
            &plan.actions,
            plan.frame.width,
            plan.frame.height,
            !anchor.label().is_empty(),
        )?;
        let fresh = driver.locate(anchor, self)?;
        ensure!(plan.frame.aligned(&fresh), "送出前定位已改變，請重新預覽");
        self.dispatch_actions(plan, &fresh, driver, report)
    }

    fn dispatch_actions(
        &self,
        plan: &Preview,
        reference: &Frame,
        driver: &mut (impl DesktopDriver + ?Sized),
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        for (index, action) in plan.actions.iter().enumerate() {
            self.await_input_gap(plan, reference, driver, report)?;
            driver
                .dispatch_action(action, self)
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
        reference: &Frame,
        driver: &mut (impl DesktopDriver + ?Sized),
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        let mut waiting = false;
        loop {
            self.check()?;
            if !driver.user_input_active() {
                let checked = (|| {
                    if waiting {
                        let anchor = plan.anchor()?;
                        let fresh = driver.locate(anchor, self)?;
                        plan.frame.check_after_wait(&fresh, reference, anchor)?;
                    }
                    driver.check_target()
                })();
                self.check()?;
                // Revalidate desktop reads that overlap a manual switch.
                if !driver.user_input_active() {
                    checked?;
                    if waiting {
                        report(Progress::Status("已重新核對視窗，繼續背景執行。".into()));
                    }
                    return self.check();
                }
            }
            if !waiting {
                report(Progress::Status(
                    "背景執行中，等候鍵盤與滑鼠操作暫停…".into(),
                ));
                waiting = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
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
