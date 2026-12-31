//! WASM 腳本的 WIT 綁定與匯出。

mod bindings {
    wit_bindgen::generate!({ world: "targeted-input-script" });
}
#[doc(inline)]
pub use bindings::{Action, Drag, Point, Scroll, ScrollDirection, ValueEdit, WindowSelector};

mod api;

#[allow(dead_code)]
mod defaults {
    pub use super::WindowSelector;
    pub fn target() -> WindowSelector {
        WindowSelector::new()
    }
    pub fn anchor_text() -> Option<String> {
        None
    }
}

mod script {
    #[allow(unused_imports)]
    use super::defaults::*;
    include!("script.rs");

    pub(super) fn declared_target() -> super::WindowSelector {
        target()
    }
    #[allow(clippy::useless_conversion)]
    pub(super) fn declared_anchor() -> Option<String> {
        anchor_text().into()
    }
}

struct Script;
impl bindings::Guest for Script {
    fn target() -> WindowSelector {
        script::declared_target()
    }
    fn anchor_text() -> Option<String> {
        script::declared_anchor()
    }

    // Scripts can return either Action values or legacy Point values.
    #[allow(clippy::useless_conversion)]
    fn actions(anchor: Point, width: u32, height: u32) -> Result<Vec<Action>, String> {
        script::plan(anchor, width, height).map(|items| items.into_iter().map(Into::into).collect())
    }
}
bindings::export!(Script with_types_in bindings);
