use super::{Action, Point};

// 選擇測試視窗，並先聚焦空白文字欄位。
pub fn plan(_: Point, _: u32, _: u32) -> Result<Vec<Action>, String> {
    Ok(vec![Action::type_text("Rustomation")])
}
