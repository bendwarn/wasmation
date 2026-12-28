use super::{Action, Point};

// 先聚焦測試視窗內的空白文字欄位。此範例不會按 Enter。
pub fn plan(_: Point, _: u32, _: u32) -> Result<Vec<Action>, String> {
    Ok(vec![
        Action::type_text("Rust"),
        Action::press_key("shift+left"),
        Action::press_key("right"),
        Action::type_text(" 測試"),
    ])
}
