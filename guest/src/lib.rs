wit_bindgen::generate!({ world: "targeted-script" });
use exports::automation::desktop::planner::{
    Guest as Planner, Point,
};

impl WindowSelector {
    pub fn new() -> Self {
        Self {
            bundle_id: None,
            app: None,
            title_contains: None,
        }
    }

    pub fn bundle_id(mut self, id: &str) -> Self {
        self.bundle_id = Some(id.into());
        self
    }

    pub fn app(mut self, name: &str) -> Self {
        self.app = Some(name.into());
        self
    }

    pub fn title_contains(mut self, text: &str) -> Self {
        self.title_contains = Some(text.into());
        self
    }
}

impl Default for WindowSelector {
    fn default() -> Self {
        Self::new()
    }
}

mod defaults {
    pub use super::WindowSelector;
    #[allow(
        dead_code,
        reason = "Only scripts without their own target() use the fallback"
    )]
    pub fn target() -> WindowSelector {
        WindowSelector::new()
    }
}

mod script {
    // A local target() shadows the glob import. Old scripts
    // need neither a source rewrite nor a separate build.
    #[allow(unused_imports)]
    use super::defaults::*;

    include!("script.rs");

    pub(super) fn declared_target() -> super::WindowSelector {
        target()
    }
}

impl Guest for Script {
    fn target() -> WindowSelector {
        script::declared_target()
    }
}

struct Script;

impl Planner for Script {
    fn anchor_text() -> String {
        script::anchor_text()
    }

    fn plan(
        anchor: Point,
        width: u32,
        height: u32,
    ) -> Result<Vec<Point>, String> {
        script::plan(anchor, width, height)
    }
}

export!(Script);
