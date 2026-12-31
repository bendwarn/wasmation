//! Keep a user-started job active in the background and sample aggregate HID state.
use anyhow::{Result, ensure};
use cua_driver_contract::{ActionDeliveryMode, ActionRoute};
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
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
        | CGEventFlags::MaskShift;
    // The SecondaryFn flag can remain set after Fn is released. Read the
    // hardware key state for kVK_Function instead of treating it as held.
    const FN_KEY_CODE: u16 = 0x3f;
    CGEventSource::flags_state(hid).intersects(modifiers)
        || CGEventSource::key_state(hid, FN_KEY_CODE)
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

pub(super) fn check_delivery(
    route: ActionRoute,
    delivery: Option<ActionDeliveryMode>,
) -> Result<()> {
    ensure!(
        route != ActionRoute::GlobalInput && delivery == Some(ActionDeliveryMode::Background),
        "無法確認背景派送，已停止後續操作"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
