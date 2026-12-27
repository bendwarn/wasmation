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
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    #[cfg(any(feature = "desktop", test))]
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

#[derive(Clone, Debug, PartialEq)]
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
    Demo,
    Script,
    Window(Window),
}

#[derive(Clone)]
pub enum Source {
    Rust(String),
    Component(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Preview,
    Execute,
}

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub anchor: Point,
    #[cfg(feature = "desktop")]
    pub image: Option<String>,
}

#[derive(Clone)]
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
            && self.frame.width == other.frame.width
            && self.frame.height == other.frame.height
            && close(self.frame.anchor, other.frame.anchor)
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
    fn check_target(&mut self) -> Result<()>;
    fn click(&mut self, point: Point) -> Result<()>;
}

pub struct Demo;
impl DesktopDriver for Demo {
    fn locate(&mut self, label: &str) -> Result<Frame> {
        ensure!(
            label == "武器",
            "模擬視窗找不到「{label}」，可用的定位文字為「武器」"
        );
        Ok(Frame {
            width: 2880,
            height: 1800,
            anchor: Point { x: 300., y: 200. },
            #[cfg(feature = "desktop")]
            image: None,
        })
    }
    fn check_target(&mut self) -> Result<()> {
        Ok(())
    }
    fn click(&mut self, _: Point) -> Result<()> {
        std::thread::sleep(Duration::from_millis(120));
        Ok(())
    }
}

pub enum Progress {
    Status(String),
    Plan(Arc<Preview>),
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
        for (index, &point) in plan.points.iter().enumerate() {
            self.cancel.check()?;
            driver.check_target()?;
            self.cancel.check()?;
            driver
                .click(point)
                .with_context(|| format!("第 {} 點未能確認，已停止，不會重試", index + 1))?;
            report(Progress::Clicked(index + 1));
        }
        Ok(())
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
mod tests;
