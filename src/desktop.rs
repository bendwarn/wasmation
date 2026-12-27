//! Native calls stay here; no SDK objects cross the WIT or UI boundary.
mod background;

use crate::{
    permissions::Access,
    planner::Point,
    run::{DesktopDriver, Frame, Mode, Window},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cua_driver_contract::{
    ActionEffect, ActionTarget, AppInfo, ClickButton, ClickInput, ClickPosition,
    GetWindowStateInput, InputDeliveryMode, ListAppsInput, ListWindowsInput, WindowStateOutput,
};
use cua_driver_sdk::CuaDriver;
use std::{sync::Arc, time::Duration};

pub struct Desktop {
    rt: tokio::runtime::Runtime,
    driver: Arc<CuaDriver>,
}

impl Desktop {
    pub fn new() -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let driver = {
            let _enter = rt.enter();
            CuaDriver::create(None)?
        };
        Ok(Self { rt, driver })
    }
    pub fn apps(&self) -> Result<Vec<AppInfo>> {
        Ok(self
            .rt
            .block_on(self.driver.list_apps(ListAppsInput {}))?
            .apps)
    }

    pub fn windows(&self, pid: Option<u32>) -> Result<Vec<Window>> {
        let list = self
            .rt
            .block_on(self.driver.list_windows(ListWindowsInput {
                pid,
                on_screen_only: Some(true),
            }))?;
        Ok(list
            .windows
            .into_iter()
            .filter(|w| {
                w.is_on_screen
                    && w.on_current_space != Some(false)
                    && w.minimized != Some(true)
                    && w.kind.is_none()
                    && w.layer.unwrap_or(0) == 0
                    && w.bounds.width > 0.
                    && w.bounds.height > 0.
            })
            .filter_map(|w| {
                let pid = w.pid?;
                if pid == std::process::id() {
                    return None;
                }
                // Cua WindowInfo has no bundle ID. Look up just this running
                // process, avoiding an installed-app scan on every click.
                let bundle_id =
                    objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(
                        pid.try_into().ok()?,
                    )
                    .and_then(|app| app.bundleIdentifier())
                    .map(|id| id.to_string());
                Some(Window {
                    bundle_id,
                    pid,
                    id: w.window_id,
                    title: w.title,
                    app: w.app_name,
                    bounds: [w.bounds.x, w.bounds.y, w.bounds.width, w.bounds.height],
                })
            })
            .collect())
    }
    pub fn bind<'a>(&'a self, window: &'a Window, mode: Mode) -> LiveWindow<'a> {
        LiveWindow {
            mode,
            desktop: self,
            window,
            last: None,
            _activity: (mode == Mode::Execute).then(background::Activity::begin),
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.driver.shutdown());
    }
}

pub struct LiveWindow<'a> {
    mode: Mode,
    desktop: &'a Desktop,
    window: &'a Window,
    last: Option<image::RgbImage>,
    _activity: Option<background::Activity>,
}

impl LiveWindow<'_> {
    fn capture(&self, tree: bool) -> Result<(WindowStateOutput, Vec<u8>)> {
        let window = self.window;
        let state = self
            .desktop
            .rt
            .block_on(self.desktop.driver.get_window_state(GetWindowStateInput {
                pid: window.pid,
                window_id: window.id,
                session: None,
                query: None,
                include_accessibility_tree: Some(tree),
                include_screenshot: Some(true),
                screenshot_out_file: None,
                max_elements: None,
                max_depth: None,
                max_image_dimension: Some(0),
                timeout_ms: None,
                tree_format: None,
                since: None,
                verbose: None,
                full_output: None,
            }))?;
        ensure!(
            state.pid == window.pid
                && state.window_id == window.id
                && state.screenshot_frame_valid != Some(false),
            "快照不屬於選定視窗或畫面已失效"
        );
        let image = state.images.first().context("無法擷取目標視窗")?;
        let bytes = STANDARD.decode(&image.data_base64)?;
        Ok((state, bytes))
    }

    fn ax_anchor(&self, state: &WindowStateOutput, label: &str, w: u32, h: u32) -> Option<Point> {
        let [left, top, width, height] = self.window.bounds;
        let mut hits = state
            .elements
            .as_ref()?
            .iter()
            .filter(|e| e.label.as_deref() == Some(label) || e.value.as_deref() == Some(label))
            .filter_map(|e| e.frame.as_ref())
            .filter(|f| f.w > 0. && f.h > 0.)
            .map(|f| Point {
                x: (f.x + f.w / 2. - left) * w as f64 / width,
                y: (f.y + f.h / 2. - top) * h as f64 / height,
            })
            .filter(|p| (0.0..w as f64).contains(&p.x) && (0.0..h as f64).contains(&p.y));
        let point = hits.next()?;
        hits.next().is_none().then_some(point)
    }
}

impl DesktopDriver for LiveWindow<'_> {
    fn window(&self) -> Option<&Window> {
        Some(self.window)
    }
    fn user_input_active(&self) -> bool {
        background::user_input_active()
    }

    fn check_target(&mut self) -> Result<()> {
        Access::live(self.mode).check(Access::current())?;
        let windows = self.desktop.windows(Some(self.window.pid))?;
        ensure!(
            windows.contains(self.window),
            "視窗已關閉、移動或變更，請重新選擇"
        );
        Ok(())
    }

    fn locate(&mut self, label: &str) -> Result<Frame> {
        self.check_target()?;
        // A preview can use OCR alone. Never request an AX tree if the
        // host has no Accessibility grant.
        let tree = Access::current().accessibility;
        let (state, bytes) = self.capture(tree)?;
        let image = image::load_from_memory(&bytes)?.into_rgb8();
        let (width, height) = image.dimensions();
        let anchor = match self.ax_anchor(&state, label, width, height) {
            Some(point) => point,
            None => crate::vision::anchor(&bytes, label, width, height)?,
        };
        self.last = Some(image);
        #[cfg(feature = "desktop")]
        let snap = &state.images[0];
        Ok(Frame {
            width,
            height,
            anchor,
            #[cfg(feature = "desktop")]
            image: Some(format!(
                "data:{};base64,{}",
                snap.mime_type, snap.data_base64
            )),
        })
    }

    fn click(&mut self, point: Point) -> Result<()> {
        ensure!(self.mode == Mode::Execute, "預覽模式不可點擊");
        Access::live(Mode::Execute).check(Access::current())?;
        let before = self.last.as_ref().context("缺少初始快照")?;
        let front = background::front_pid();
        let result = self
            .desktop
            .rt
            .block_on(self.desktop.driver.click(click_input(self.window, point)))?;
        match result.effect {
            ActionEffect::Refused | ActionEffect::Partial | ActionEffect::SuspectedNoop => bail!(
                "{}",
                result
                    .summary
                    .unwrap_or_else(|| format!("{:?}", result.effect))
            ),
            ActionEffect::Confirmed | ActionEffect::Unverifiable => {}
        }
        background::check_delivery(result.route, result.delivery.as_ref().map(|d| d.mode))?;
        // Pixel input frequently has no accessibility acknowledgement. Observe
        // the clicked area instead of blindly replaying an uncertain event.
        for delay in [180, 320] {
            std::thread::sleep(Duration::from_millis(delay));
            let (_, bytes) = self.capture(false)?;
            let after = image::load_from_memory(&bytes)?.into_rgb8();
            ensure!(
                before.dimensions() == after.dimensions(),
                "視窗解析度已改變"
            );
            background::check_focus(self.window.pid, front, background::front_pid())?;
            if result.effect == ActionEffect::Confirmed || changed(before, &after, point) {
                self.last = Some(after);
                return Ok(());
            }
        }
        bail!("無法確認點擊區域有變化")
    }
}

fn click_input(window: &Window, point: Point) -> ClickInput {
    ClickInput {
        target: ActionTarget::Window {
            pid: window.pid,
            window_id: window.id,
        },
        position: ClickPosition::Coordinates {
            x: point.x,
            y: point.y,
        },
        delivery_mode: InputDeliveryMode::Background,
        button: Some(ClickButton::Left),
        count: Some(1),
        session: None,
    }
}

fn changed(before: &image::RgbImage, after: &image::RgbImage, point: Point) -> bool {
    let (x, y) = (point.x as u32, point.y as u32);
    let mut diff = 0;
    for row in y.saturating_sub(48)..(y + 48).min(before.height()) {
        for col in x.saturating_sub(48)..(x + 48).min(before.width()) {
            let a = before.get_pixel(col, row);
            let b = after.get_pixel(col, row);
            if a.0.into_iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 32) {
                diff += 1
            }
        }
    }
    diff >= 180
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_click_uses_window_identity_and_unscaled_screenshot_pixels() {
        let window = Window {
            pid: 37,
            id: 123,
            app: "Brave Browser".into(),
            title: "神姬計劃X".into(),
            bundle_id: Some("com.brave.Browser".into()),
            bounds: [60., 75., 1440., 900.],
        };
        let point = Point {
            x: 1877.75,
            y: 1366.5,
        };
        let input = click_input(&window, point);
        assert!(matches!(
            input.target,
            ActionTarget::Window {
                pid: 37,
                window_id: 123
            }
        ));
        assert!(matches!(input.position, ClickPosition::Coordinates { x, y }
            if x == point.x && y == point.y));
        assert!(matches!(input.delivery_mode, InputDeliveryMode::Background));
        assert!(matches!(input.button, Some(ClickButton::Left)));
        assert_eq!(input.count, Some(1));
    }

    #[test]
    fn local_evidence_ignores_unrelated_changes_and_clips_to_edges() {
        let before = image::RgbImage::new(180, 180);
        let mut after = before.clone();
        for y in 0..16 {
            for x in 0..16 {
                after.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
        assert!(!changed(&before, &after, Point { x: 179., y: 179. }));
        assert!(changed(&before, &after, Point { x: 0., y: 0. }));
    }
}
