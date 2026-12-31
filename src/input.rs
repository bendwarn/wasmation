//! Parsing and validation shared by the preview client and the service.
use crate::planner::{Action, Point, ScrollDirection};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;

/// Parsed key and canonical modifiers for Cua. Unknown modifiers must never
/// become an unmodified keystroke.
#[derive(Debug, PartialEq)]
pub struct Chord {
    /// 不含修飾鍵的主鍵，小寫名稱。
    pub key: String,
    /// 依輸入順序正規化為 `cmd`、`ctrl`、`alt`、`shift`。
    pub modifiers: Vec<String>,
}

impl Chord {
    /// 解析一個按鍵或以 `+` 分隔的快捷鍵。未知鍵名或重複的修飾鍵都會回傳錯誤。
    ///
    /// ```
    /// use rustomation::input::Chord;
    /// let chord = Chord::parse("Command+Shift+Z").unwrap();
    /// assert_eq!(chord.key, "z");
    /// assert_eq!(chord.modifiers, ["cmd", "shift"]);
    /// assert!(Chord::parse("cmd+command+z").is_err());
    /// ```
    pub fn parse(raw: &str) -> Result<Self> {
        ensure!(raw.len() <= 64, "快捷鍵超過 64 bytes");
        let value = raw.to_ascii_lowercase();
        let mut parts = value.split('+').map(str::trim);
        let key = parts.next_back().unwrap_or_default();
        let mut modifiers = Vec::new();
        for part in parts {
            let name = match part {
                "cmd" | "command" | "meta" | "super" => "cmd",
                "ctrl" | "control" => "ctrl",
                "alt" | "option" => "alt",
                "shift" => "shift",
                _ => bail!("未知修飾鍵，請使用 cmd、ctrl、alt 或 shift"),
            };
            ensure!(!modifiers.iter().any(|m| m == name), "修飾鍵不可重複");
            modifiers.push(name.to_owned());
        }
        let named = matches!(
            key,
            "enter"
                | "return"
                | "esc"
                | "escape"
                | "tab"
                | "space"
                | "delete"
                | "backspace"
                | "del"
                | "forward_delete"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "up"
                | "down"
                | "left"
                | "right"
                | "f1"
                | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        );
        let ascii = key.len() == 1
            && (key.as_bytes()[0].is_ascii_alphanumeric() || "-=[]\\;',./`".contains(key));
        ensure!(
            named || ascii,
            "不支援的按鍵，請指定單一鍵名或改用 type_text"
        );
        Ok(Self {
            key: key.into(),
            modifiers,
        })
    }
}

impl Action {
    /// Short, displayable description. Do not expose entered text in logs.
    pub fn description(&self) -> String {
        match self {
            Self::Click(p) => format!("{:.0}, {:.0}", p.x, p.y),
            Self::DoubleClick(p) => format!("雙擊 {:.0}, {:.0}", p.x, p.y),
            Self::PressKey(chord) => format!("按鍵 {chord}"),
            Self::TypeText(text) => format!("輸入 {} 字元", text.chars().count()),
            Self::Scroll(scroll) => format!(
                "在 {:.0}, {:.0} 向{}捲動 {} 格",
                scroll.at.x,
                scroll.at.y,
                scroll.direction.label(),
                scroll.amount
            ),
            Self::Drag(drag) => format!(
                "拖曳 {:.0}, {:.0} → {:.0}, {:.0}",
                drag.start.x, drag.start.y, drag.end.x, drag.end.y
            ),
            Self::SetValue(edit) => format!(
                "設定「{}」的值（{} 字元）",
                edit.element,
                edit.value.chars().count()
            ),
        }
    }

    /// 點擊或雙擊的位置，用於既有的點擊統計和預覽座標。
    pub fn point(&self) -> Option<Point> {
        match self {
            Self::Click(p) | Self::DoubleClick(p) => Some(*p),
            _ => None,
        }
    }
}

impl ScrollDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Up => "上",
            Self::Down => "下",
            Self::Left => "左",
            Self::Right => "右",
        }
    }
}

// The first socket clients sent plain points in a "points" field. Preserve
// those batches while keeping a single canonical list after decoding.
pub(crate) fn decode_actions<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<Action>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Batch {
        Actions(Vec<Action>),
        Points(Vec<Point>),
    }
    Ok(match Batch::deserialize(de)? {
        Batch::Actions(actions) => actions,
        Batch::Points(points) => points.into_iter().map(Action::Click).collect(),
    })
}

/// Validate the complete sequence before sending the first action.
pub(crate) fn validate(actions: &[Action], width: u32, height: u32, label: &str) -> Result<()> {
    ensure!(
        !actions.is_empty() && actions.len() <= 256,
        "計畫需包含 1 至 256 個操作"
    );
    ensure!(
        label.is_empty() || (!label.trim().is_empty() && label.len() <= 256),
        "定位文字無效"
    );
    let mut seen = HashSet::new();
    let mut bytes = 0;
    for (i, action) in actions.iter().enumerate() {
        let n = i + 1;
        let check_point = |p: Point| -> Result<()> {
            ensure!(
                !label.is_empty(),
                "第 {n} 步使用截圖座標，請提供 anchor_text()"
            );
            ensure!(
                (0.0..width as f64).contains(&p.x) && (0.0..height as f64).contains(&p.y),
                "第 {n} 步座標無效或越界"
            );
            Ok(())
        };
        match action {
            Action::Click(p) | Action::DoubleClick(p) => {
                check_point(*p)?;
                ensure!(
                    seen.insert((p.x as u32, p.y as u32)),
                    "第 {n} 步點擊位置重複"
                );
            }
            Action::Scroll(scroll) => {
                check_point(scroll.at)?;
                ensure!(
                    (1..=50).contains(&scroll.amount),
                    "第 {n} 步捲動量須在 1 至 50 格之間"
                );
            }
            Action::Drag(drag) => {
                check_point(drag.start)?;
                check_point(drag.end)?;
                ensure!(
                    (drag.start.x as u32, drag.start.y as u32)
                        != (drag.end.x as u32, drag.end.y as u32),
                    "第 {n} 步拖曳的起點和終點須在不同像素"
                );
            }
            Action::PressKey(raw) => {
                Chord::parse(raw).with_context(|| format!("第 {n} 步按鍵無效"))?;
            }
            Action::TypeText(text) => {
                bytes += text.len();
                ensure!(bytes <= 16 * 1024, "整批文字超過 16 KiB");
                ensure!(
                    !text.is_empty() && !text.chars().any(char::is_control),
                    "第 {n} 步文字不可為空或包含控制字元，請用 press_key 送出功能鍵"
                );
            }
            Action::SetValue(edit) => {
                ensure!(
                    !edit.element.trim().is_empty()
                        && edit.element.len() <= 256
                        && !edit.element.chars().any(char::is_control),
                    "第 {n} 步無障礙元素名稱無效"
                );
                ensure!(
                    !edit.value.chars().any(char::is_control),
                    "第 {n} 步欄位值不可包含控制字元"
                );
                bytes += edit.value.len();
                ensure!(bytes <= 16 * 1024, "整批文字超過 16 KiB");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_have_one_non_modifier_key() {
        let chord = Chord::parse("Command + Shift + Z").unwrap();
        assert_eq!(chord.key, "z");
        assert_eq!(chord.modifiers, ["cmd", "shift"]);
        for valid in ["enter", "f12", "ctrl+alt+left", "A", "cmd+="] {
            Chord::parse(valid).unwrap();
        }
        for invalid in [
            "",
            "ctrl+",
            "optx+a",
            "shift",
            "cmd+command+a",
            "cmd++z",
            "a+b",
            "f13",
            "測試",
        ] {
            assert!(Chord::parse(invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn text_is_bounded_and_never_printed() {
        for invalid in ["".into(), "line\nbreak".into(), "界".repeat(5500)] {
            assert!(validate(&[Action::TypeText(invalid)], 50, 50, "").is_err());
        }
        let action = Action::TypeText("中文+abc".into());
        assert_eq!(action.description(), "輸入 6 字元");
        validate(&[action], 50, 50, "").unwrap();
        assert!(validate(&[Action::Click(Point { x: 1., y: 2. })], 50, 50, "").is_err());
    }
}
