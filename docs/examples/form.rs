use super::{Action, Point};

pub fn target() -> WindowSelector {
    WindowSelector::new()
        .bundle_id("com.brave.Browser")
        .title_contains("測試表單")
}

pub fn anchor_text() -> String {
    "搜尋".into()
}

pub fn plan(anchor: Point, width: u32, _: u32) -> Result<Vec<Action>, String> {
    let field = Point {
        x: anchor.x + 120.0,
        y: anchor.y,
    };
    if field.x >= f64::from(width) {
        return Err("輸入框超出視窗".into());
    }
    Ok(vec![
        Action::Click(field),
        Action::type_text("Rust"),
        Action::press_key("tab"),
    ])
}
