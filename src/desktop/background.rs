//! Keep a user-started job running while the editor is in the Dock. Only
//! sample aggregate HID state, never install an event tap or read key values.
use anyhow::{Result, ensure};
use cua_driver_contract::{ActionDeliveryMode, ActionRoute};
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::NSWorkspace;
use objc2_core_graphics::{
    CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventType, CGMouseButton,
};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};

pub(super) struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Activity {
    pub(super) fn begin() -> Self {
        Self(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                ns_string!("Running a Rustomation script"),
            ),
        )
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: the token came from beginActivity above and is ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) }
    }
}

pub(super) fn user_input_active() -> bool {
    // Cua may briefly make an inactive Chromium window key without raising
    // it. Wait for a gap in manual input. Pointer motion alone is harmless.
    let hid = CGEventSourceStateID::HIDSystemState;
    let modifiers = CGEventFlags::MaskCommand
        | CGEventFlags::MaskControl
        | CGEventFlags::MaskAlternate
        | CGEventFlags::MaskShift
        | CGEventFlags::MaskSecondaryFn;
    CGEventSource::flags_state(hid).intersects(modifiers)
        || [
            CGMouseButton::Left,
            CGMouseButton::Right,
            CGMouseButton::Center,
        ]
        .into_iter()
        .any(|button| CGEventSource::button_state(hid, button))
        || [
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
            CGEventType::LeftMouseUp,
            CGEventType::RightMouseUp,
            CGEventType::OtherMouseUp,
            CGEventType::ScrollWheel,
        ]
        .into_iter()
        .any(|event| CGEventSource::seconds_since_last_event_type(hid, event) < 0.35)
}

pub(super) fn front_pid() -> Option<u32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()?
        .processIdentifier()
        .try_into()
        .ok()
}

pub(super) fn check_focus(target: u32, before: Option<u32>, after: Option<u32>) -> Result<()> {
    // Switching between the user's own apps is fine. Never force the old
    // app back to the front, even if the target appears to have activated.
    ensure!(
        before == Some(target) || after != Some(target),
        "目標 App 切到前景，已停止後續點擊"
    );
    Ok(())
}

pub(super) fn check_delivery(
    route: ActionRoute,
    delivery: Option<ActionDeliveryMode>,
) -> Result<()> {
    ensure!(
        route != ActionRoute::GlobalInput && delivery == Some(ActionDeliveryMode::Background),
        "無法確認背景派送，已停止後續點擊"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires a logged-in, idle macOS desktop"]
    fn native_idle_gap_is_detected_without_sending_events() {
        let _activity = Activity::begin();
        assert!(front_pid().is_some());
        for _ in 0..100 {
            if !user_input_active() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("No idle input gap within five seconds");
    }

    #[test]
    fn only_confirmed_background_routes_can_continue() {
        use ActionDeliveryMode::*;
        assert!(check_delivery(ActionRoute::SyntheticEvents, Some(Background)).is_ok());
        assert!(check_delivery(ActionRoute::Accessibility, Some(Background)).is_ok());
        assert!(check_delivery(ActionRoute::GlobalInput, Some(Background)).is_err());
        for mode in [None, Some(Unknown), Some(Foreground), Some(NotApplicable)] {
            assert!(check_delivery(ActionRoute::SyntheticEvents, mode).is_err());
        }
    }

    #[test]
    fn changing_work_apps_is_allowed_but_target_activation_stops_the_run() {
        assert!(check_focus(8, Some(4), Some(5)).is_ok());
        assert!(check_focus(8, Some(8), Some(8)).is_ok());
        assert!(check_focus(8, Some(4), Some(8)).is_err());
    }
}
