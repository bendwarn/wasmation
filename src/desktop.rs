//! Native calls stay here; no SDK objects cross the WIT or UI boundary.
use crate::{
    planner::Point,
    run::{DesktopDriver, Frame, Window},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cua_driver_contract::{
    ActionEffect, ActionTarget, AppInfo, ClickButton, ClickInput, ClickPosition,
    GetWindowStateInput, InputDeliveryMode, ListAppsInput, ListWindowsInput, WindowStateOutput,
};
use cua_driver_sdk::CuaDriver;
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Accessibility,
    ScreenRecording,
}

impl Permission {
    pub fn open(self) -> Result<()> {
        let url = match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
        };
        let exit = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
            .context("無法開啟系統設定")?;
        ensure!(exit.success(), "請手動開啟「系統設定」的「隱私權與安全性」");
        Ok(())
    }

    fn name(self) -> &'static str {
        match self {
            Self::Accessibility => "輔助使用",
            Self::ScreenRecording => "螢幕錄製",
        }
    }
}

fn missing_permissions(status: cua_driver_sdk::MacOsPermissionStatus) -> Vec<Permission> {
    let mut missing = Vec::new();
    if !status.accessibility {
        missing.push(Permission::Accessibility);
    }
    if !status.screen_recording {
        missing.push(Permission::ScreenRecording);
    }
    missing
}

pub fn permissions(request: bool) -> Result<()> {
    let status = if request {
        cua_driver_sdk::request_mac_os_permissions()
    } else {
        cua_driver_sdk::current_mac_os_permission_status()
    };
    let missing = missing_permissions(status);
    if let Some(first) = missing.first() {
        // macOS may suppress repeated permission prompts. Navigate explicitly
        // only for a user-initiated request, never while checking a live run.
        if request {
            first.open()?;
        }
        let names = missing
            .iter()
            .map(|p| p.name())
            .collect::<Vec<_>>()
            .join("」和「");
        bail!(
            "請為 Automation 或啟動 CLI 的終端機開啟「{names}」。如未列出，按「＋」加入，再重新檢查。"
        );
    }
    Ok(())
}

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
    pub fn bind<'a>(&'a self, window: &'a Window) -> LiveWindow<'a> {
        LiveWindow {
            desktop: self,
            window,
            last: None,
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.driver.shutdown());
    }
}

pub struct LiveWindow<'a> {
    desktop: &'a Desktop,
    window: &'a Window,
    last: Option<image::RgbImage>,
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
    fn check_target(&mut self) -> Result<()> {
        permissions(false)?;
        let windows = self.desktop.windows(Some(self.window.pid))?;
        ensure!(
            windows.contains(self.window),
            "視窗已關閉、移動或變更，請重新選擇"
        );
        Ok(())
    }

    fn locate(&mut self, label: &str) -> Result<Frame> {
        self.check_target()?;
        let (state, bytes) = self.capture(true)?;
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
        let before = self.last.as_ref().context("缺少初始快照")?;
        let result = self
            .desktop
            .rt
            .block_on(self.desktop.driver.click(ClickInput {
                target: ActionTarget::Window {
                    pid: self.window.pid,
                    window_id: self.window.id,
                },
                position: ClickPosition::Coordinates {
                    x: point.x,
                    y: point.y,
                },
                delivery_mode: InputDeliveryMode::Background,
                button: Some(ClickButton::Left),
                count: Some(1),
                session: None,
            }))?;
        match result.effect {
            ActionEffect::Refused | ActionEffect::Partial | ActionEffect::SuspectedNoop => bail!(
                "{}",
                result
                    .summary
                    .unwrap_or_else(|| format!("{:?}", result.effect))
            ),
            ActionEffect::Confirmed | ActionEffect::Unverifiable => {}
        }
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
            if result.effect == ActionEffect::Confirmed || changed(before, &after, point) {
                self.last = Some(after);
                return Ok(());
            }
        }
        bail!("無法確認點擊區域有變化")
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
    fn authorization_opens_only_the_first_missing_pane() {
        use Permission::*;
        use cua_driver_sdk::MacOsPermissionStatus;
        for (accessibility, screen_recording, first) in [
            (false, false, Some(Accessibility)),
            (true, false, Some(ScreenRecording)),
            (false, true, Some(Accessibility)),
            (true, true, None),
        ] {
            assert_eq!(
                missing_permissions(MacOsPermissionStatus {
                    accessibility,
                    screen_recording
                })
                .first()
                .copied(),
                first
            );
        }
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
