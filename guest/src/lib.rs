wit_bindgen::generate!({ world: "click-script" });
use exports::automation::desktop::planner::{Guest, Point};

mod script;

struct Script;

impl Guest for Script {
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
