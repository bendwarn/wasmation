//! Translate Rustomation's window operations to the official Cua daemon.
mod background;
mod mcp;
#[cfg(test)]
mod parallel_test;

use crate::{
    permissions::Access,
    planner::{Action, Point},
    run::{Cancel, DesktopDriver, Frame, Mode, Window},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cua_driver_contract::{
    ActionDeliveryMode, ActionEffect, ActionRoute, ActionTarget, AppInfo, ClickButton, ClickInput,
    ClickPosition, InputDeliveryMode, ListAppsOutput, ListWindowsOutput, SnapshotImage,
    WindowStateOutput,
};
use rustomation::input::Chord;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};

#[derive(Deserialize)]
struct PermissionReport {
    #[serde(flatten)]
    access: Access,
    source: PermissionSource,
}

#[derive(Deserialize)]
struct PermissionSource {
    attribution: String,
    responsible_bundle_id: String,
}

fn reported_access(data: Value) -> Result<Access> {
    if data["daemon_running"] == false {
        bail!("CuaDriver.app 尚未啟動，請執行 rustomation permissions --request");
    }
    if data["status"] == "unknown" {
        bail!("CuaDriver.app 尚未回報權限，請完成 Cua 的授權引導後重新檢查");
    }
    let report: PermissionReport =
        serde_json::from_value(data).context("Cua Driver 權限回覆格式不相容")?;
    ensure!(
        report.source.attribution == "driver-daemon"
            && report.source.responsible_bundle_id == "com.trycua.driver",
        "請透過官方授權引導啟動 CuaDriver.app，讓 macOS 將權限歸給該 App"
    );
    Ok(report.access)
}

pub fn permissions(request: bool) -> Result<Access> {
    let executable = mcp::executable()?;
    if request {
        let mut guide = std::process::Command::new(executable)
            .args(["permissions", "grant"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("無法啟動 Cua Driver 官方授權引導")?;
        std::thread::spawn(move || {
            let _ = guide.wait();
        });
    }
    // Status stays available while a job owns the desktop MCP connection.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let output = runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(8),
            tokio::process::Command::new(executable)
                .args(["permissions", "status", "--json"])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .context("讀取 CuaDriver.app 權限逾時")?
        .context("無法讀取 CuaDriver.app 權限")
    })?;
    let data = serde_json::from_slice(&output.stdout).context("無法讀取 Cua Driver 權限回覆")?;
    reported_access(data)
}

#[derive(Deserialize)]
struct ActionOutcome {
    effect: ActionEffect,
    route: ActionRoute,
    delivery: Option<Delivery>,
}

#[derive(Deserialize)]
struct Delivery {
    mode: ActionDeliveryMode,
}

pub struct Desktop {
    rt: tokio::runtime::Runtime,
    session: Option<mcp::Session>,
}

impl Desktop {
    pub fn new() -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        Ok(Self { rt, session: None })
    }

    fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: Option<&Cancel>,
    ) -> Result<mcp::ToolReply> {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        if self.session.is_none() {
            self.session = Some(self.rt.block_on(mcp::Session::connect())?);
        }
        let session = self.session.as_mut().unwrap();
        match self.rt.block_on(session.tool(name, arguments, cancel)) {
            Ok(reply) => reply.checked(name),
            Err(error) => {
                // A request may have reached the daemon. Discard the session
                // and let the job fail without replaying that request.
                self.close_session();
                Err(error)
            }
        }
    }

    fn close_session(&mut self) {
        if let Some(session) = self.session.take() {
            self.rt.block_on(session.close());
        }
    }

    pub fn access(&mut self) -> Result<Access> {
        reported_access(
            self.tool("check_permissions", json!({"prompt": false}), None)?
                .structured_content,
        )
    }

    pub fn apps(&mut self) -> Result<Vec<AppInfo>> {
        self.access()?;
        let reply = self.tool("list_apps", json!({}), None)?;
        let list: ListAppsOutput = serde_json::from_value(reply.structured_content)
            .context("Cua 應用程式清單格式不相容")?;
        Ok(list.apps)
    }

    pub fn windows(&mut self, pid: Option<u32>) -> Result<Vec<Window>> {
        let mut arguments = json!({"on_screen_only": true});
        if let Some(pid) = pid {
            arguments["pid"] = json!(pid);
        }
        let reply = self.tool("list_windows", arguments, None)?;
        let list: ListWindowsOutput =
            serde_json::from_value(reply.structured_content).context("Cua 視窗清單格式不相容")?;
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
    pub fn bind<'a>(&'a mut self, window: &'a Window, mode: Mode) -> LiveWindow<'a> {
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
        self.close_session();
    }
}

pub struct LiveWindow<'a> {
    mode: Mode,
    desktop: &'a mut Desktop,
    window: &'a Window,
    last: Option<image::RgbImage>,
    _activity: Option<background::Activity>,
}

impl LiveWindow<'_> {
    fn capture(&mut self, tree: bool) -> Result<(WindowStateOutput, Vec<u8>)> {
        let window = self.window;
        let reply = self.desktop.tool(
            "get_window_state",
            json!({
                "pid": window.pid,
                "window_id": window.id,
                "include_accessibility_tree": tree,
                "include_screenshot": true,
                "max_image_dimension": 0,
                "screenshot_format": "png",
                "tree_format": "elements",
            }),
            None,
        )?;
        let mut state: WindowStateOutput =
            serde_json::from_value(reply.structured_content).context("Cua 視窗快照格式不相容")?;
        ensure!(
            state.pid == window.pid
                && state.window_id == window.id
                && state.screenshot_frame_valid != Some(false),
            "快照不屬於選定視窗或畫面已失效"
        );
        let image = reply
            .content
            .into_iter()
            .find_map(|item| match item {
                mcp::Content::Image { data, mime_type } if mime_type == "image/png" => {
                    Some(SnapshotImage {
                        data_base64: data,
                        mime_type,
                    })
                }
                _ => None,
            })
            .context("Cua 未回傳目標視窗的 PNG")?;
        let bytes = STANDARD.decode(&image.data_base64)?;
        state.images.push(image);
        Ok((state, bytes))
    }

    fn target(&self) -> ActionTarget {
        ActionTarget::Window {
            pid: self.window.pid,
            window_id: self.window.id,
        }
    }

    fn dispatch(&mut self, name: &str, arguments: Value, cancel: &Cancel) -> Result<ActionEffect> {
        let result = self.desktop.tool(name, arguments, Some(cancel))?;
        // Summaries can contain the user's text. Only consume the typed outcome.
        let action: ActionOutcome = serde_json::from_value(result.structured_content)
            .map_err(|_| anyhow::anyhow!("Cua Driver {name} 派送結果格式不相容"))?;
        ensure!(
            matches!(
                action.effect,
                ActionEffect::Confirmed | ActionEffect::Unverifiable
            ),
            "Cua Driver {name} 派送未完成（{:?}）",
            action.effect
        );
        background::check_delivery(action.route, action.delivery.map(|d| d.mode))?;
        Ok(action.effect)
    }

    fn finish_keyboard(&mut self) -> Result<()> {
        // Key events often have no observable visual effect. Don't retry, or
        // use the old screenshot as evidence for a later click.
        self.last = None;
        self.check_target()
    }

    fn check_window(&mut self) -> Result<()> {
        let windows = self.desktop.windows(Some(self.window.pid))?;
        ensure!(
            windows.contains(self.window),
            "視窗已關閉、移動或變更，請重新選擇"
        );
        Ok(())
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
        Access::live(self.mode).check(self.desktop.access()?)?;
        self.check_window()
    }

    fn locate(&mut self, label: &str, cancel: &Cancel) -> Result<Frame> {
        cancel.check()?;
        let access = self.desktop.access()?;
        Access::live(self.mode).check(access)?;
        cancel.check()?;
        self.check_window()?;
        // A preview can use OCR alone. Never request an AX tree if the
        // host has no Accessibility grant.
        let tree = !label.is_empty() && access.accessibility;
        cancel.check()?;
        let (state, bytes) = self.capture(tree)?;
        cancel.check()?;
        let image = image::load_from_memory(&bytes)?.into_rgb8();
        let (width, height) = image.dimensions();
        let anchor = if label.is_empty() {
            Point { x: 0., y: 0. }
        } else {
            match self.ax_anchor(&state, label, width, height) {
                Some(point) => point,
                None => crate::vision::anchor(&bytes, label, width, height, cancel)?,
            }
        };
        self.last = Some(image);
        let snap = &state.images[0];
        Ok(Frame {
            width,
            height,
            anchor,
            image: Some(format!(
                "data:{};base64,{}",
                snap.mime_type, snap.data_base64
            )),
        })
    }

    fn dispatch_action(&mut self, action: &Action, cancel: &Cancel) -> Result<()> {
        ensure!(self.mode == Mode::Execute, "預覽模式不可派送操作");
        let (name, mut arguments) = match action {
            Action::Click(point) => return self.click(*point, cancel),
            Action::PressKey(raw) => {
                let chord = Chord::parse(raw)?;
                (
                    "press_key",
                    json!({"key": chord.key, "modifiers": chord.modifiers}),
                )
            }
            Action::TypeText(text) => ("type_text", json!({"text": text})),
        };
        arguments["target"] = json!(self.target());
        arguments["delivery_mode"] = json!("background");
        self.check_target()?;
        self.dispatch(name, arguments, cancel)?;
        self.finish_keyboard()
    }
}

impl LiveWindow<'_> {
    fn click(&mut self, point: Point, cancel: &Cancel) -> Result<()> {
        Access::live(Mode::Execute).check(self.desktop.access()?)?;
        let before = match self.last.take() {
            Some(frame) => frame,
            None => {
                let (_, bytes) = self.capture(false)?;
                self.check_target()?;
                image::load_from_memory(&bytes)?.into_rgb8()
            }
        };
        let effect = self.dispatch(
            "click",
            serde_json::to_value(click_input(self.window, point))?,
            cancel,
        )?;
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
            self.check_target()?;
            if effect == ActionEffect::Confirmed || changed(&before, &after, point) {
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
    fn permissions_must_belong_to_the_official_daemon() {
        let mut status = json!({
            "daemon_running": true,
            "screen_recording": true,
            "accessibility": false,
            "source": {"attribution": "driver-daemon", "responsible_bundle_id": "com.trycua.driver"},
        });
        assert_eq!(reported_access(status.clone()).unwrap(), Access::WINDOWS);
        status["source"]["attribution"] = json!("caller");
        assert!(reported_access(status).is_err());
        assert!(reported_access(json!({"daemon_running": false})).is_err());
    }

    #[test]
    fn background_click_uses_window_identity_and_unscaled_screenshot_pixels() {
        let window = Window {
            pid: 37,
            id: 123,
            app: "Brave Browser".into(),
            title: "測試表單".into(),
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
