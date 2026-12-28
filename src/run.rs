//! One run owns one immutable script, one window and one cancellation flag.
use crate::{
    compiler,
    planner::{Point, Runtime, Script},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Default)]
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
pub enum Target {
    Script,
    Window(Window),
}

#[derive(Clone)]
pub enum Source {
    Rust(String),
    Component(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Preview,
    Execute,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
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
pub struct Preview {
    pub window: Option<Window>,
    pub frame: Frame,
    pub points: Vec<Point>,
    pub label: String,
}

impl Preview {
    pub fn matches(&self, other: &Self) -> bool {
        self.window == other.window
            && self.label == other.label
            && self.frame.aligned(&other.frame)
            && self.points.len() == other.points.len()
            && self
                .points
                .iter()
                .zip(&other.points)
                .all(|(&a, &b)| close(a, b))
    }
}
fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0
}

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
    fn submit(
        &mut self,
        plan: &Preview,
        cancel: &Cancel,
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        cancel.dispatch_points(plan, self, report)
    }
}

pub enum Progress {
    Status(String),
    Plan(Arc<Preview>),
    Dispatching,
    Clicked(usize),
}

pub struct Job {
    pub source: Source,
    pub mode: Mode,
    pub cancel: Cancel,
    pub prior: Option<Arc<Preview>>,
}

impl Job {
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
            "執行點擊需要指定實際視窗"
        );
        if let (Some(w), Some(rule)) = (&window, &script.target) {
            ensure!(rule.matches(w), "指定視窗不符合腳本的 target()，已停止");
        }
        let label = script.anchor()?;
        report(Progress::Status(format!("定位「{label}」")));
        let frame = driver.locate(&label)?;
        self.cancel.check()?;
        let points = script.plan(frame.anchor, frame.width, frame.height)?;
        validate(&points, frame.width, frame.height)?;
        let plan = Arc::new(Preview {
            window,
            frame,
            points,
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
        ensure!(!changed, "定位或點位已變更，已更新預覽，未送出操作");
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
        ensure!(
            !plan.label.trim().is_empty() && plan.label.len() <= 256,
            "定位文字無效"
        );
        validate(&plan.points, plan.frame.width, plan.frame.height)?;
        let fresh = driver.locate(&plan.label)?;
        ensure!(plan.frame.aligned(&fresh), "送出前定位已改變，請重新預覽");
        self.dispatch_points(plan, driver, report)
    }

    fn dispatch_points(
        &self,
        plan: &Preview,
        driver: &mut (impl DesktopDriver + ?Sized),
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        for (index, &point) in plan.points.iter().enumerate() {
            self.await_input_gap(plan, driver, report)?;
            driver
                .click(point)
                .with_context(|| format!("第 {} 點未能確認，已停止，不會重試", index + 1))?;
            report(Progress::Clicked(index + 1));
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

fn validate(points: &[Point], width: u32, height: u32) -> Result<()> {
    ensure!(
        !points.is_empty() && points.len() <= 256,
        "每次計畫需包含 1 至 256 個點"
    );
    let mut seen = HashSet::new();
    for (i, p) in points.iter().enumerate() {
        if !(0.0..width as f64).contains(&p.x) || !(0.0..height as f64).contains(&p.y) {
            bail!("第 {} 點座標無效或越界", i + 1);
        }
        ensure!(seen.insert((p.x as u32, p.y as u32)), "第 {} 點重複", i + 1);
    }
    Ok(())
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
