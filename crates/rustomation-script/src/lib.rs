//! # Rustomation 腳本 API
//!
//! 每個腳本是一個 Rust 檔案。平台以 `wasm32-wasip2` 編譯它，呼叫
//! [選窗](#選窗)、[定位](#定位) 和 [規劃](#規劃) 函式。預覽會執行規劃，
//! 只有「背景執行」或 `rustomation run` 會把操作交給服務。
//!
//! 腳本以 `use super::{Action, Point};` 匯入型別。
//! [`WindowSelector`] 已在腳本範圍內，可以直接使用。
//!
//! | 需求 | API |
//! | --- | --- |
//! | 指定來源 App 和標題 | [`WindowSelector::new`]、[`WindowSelector::bundle_id`]、[`WindowSelector::app`]、[`WindowSelector::title_contains`] |
//! | 點擊截圖上的像素 | [`Point`]、[`Action::Click`] |
//! | 按單鍵或快捷鍵 | [`Action::press_key`] |
//! | 輸入中文、英文或符號 | [`Action::type_text`] |
//!
//! 實際視窗預覽需要 CuaDriver.app 的「螢幕錄製」，執行還需「輔助使用」。
//! 用 `rustomation permissions keyboard.rs` 檢查。
//!
//! ## 鍵盤範例
//!
//! 先以 `rustomation windows` 取得視窗 ID，並讓要接收文字的輸入欄位取得焦點。
//! 將下列內容存為 `keyboard.rs`。預覽時只顯示輸入字數，不會送出按鍵。
//!
//! ```
//! # use rustomation_script::{Action, Point};
//! # fn main() { assert_eq!(script::plan(Point { x: 0.0, y: 0.0 }, 800, 600).unwrap().len(), 4); }
//! # mod script {
//! use super::{Action, Point};
//!
//! pub fn plan(_: Point, _: u32, _: u32) -> Result<Vec<Action>, String> {
//!     Ok(vec![
//!         Action::type_text("Rust"),
//!         Action::press_key("shift+left"),
//!         Action::press_key("right"),
//!         Action::type_text(" 測試"),
//!     ])
//! }
//! # }
//! ```
//!
//! ```sh
//! rustomation windows
//! rustomation preview keyboard.rs --window 1234 --json
//! # 核對視窗與輸入欄位後才執行
//! rustomation run keyboard.rs --window 1234
//! ```
//!
//! ## 選窗
//!
//! `pub fn target() -> WindowSelector` 可省略，省略時需由 GUI 或 `--window` 指定。
//! 自動選窗要求唯一符合的視窗，每項條件須為非空白字串，最多 4096 bytes。
//! 以 `rustomation windows "brv" --rust` 產生條件。手動指定的視窗也必須符合已宣告的條件。
//!
//! ```
//! # use rustomation_script::WindowSelector;
//! pub fn target() -> WindowSelector {
//!     WindowSelector::new().bundle_id("com.brave.Browser").title_contains("測試表單")
//! }
//! ```
//!
//! ## 定位
//!
//! `pub fn anchor_text() -> String` 指定在視窗內尋找的文字。
//! 文字必須非空白且最多 256 bytes。宿主先嘗試無障礙元素，再用 OCR。找不到文字會停止。純鍵盤腳本可省略此函式，
//! 此時 `anchor` 為原點，計畫不得包含點擊。畫面尺寸仍由實際截圖取得。
//!
//! ## 規劃
//!
//! `plan(anchor: Point, width: u32, height: u32)` 接收定位中心和截圖寬高，單位均為像素。
//! `plan` 必須回傳 1 至 256 個有序操作，或以 `Err(String)` 說明停止原因。
//! 舊的 `Result<Vec<Point>, String>` 仍可用於純點擊。點擊位置不可重複或超出截圖。
//! 下例先點「搜尋」標籤右方的輸入框，再輸入文字。距離需依實際畫面校準。
//!
//! ```
//! # use rustomation_script::{Action, Point};
//! # fn main() {
//! #     let anchor = Point { x: 100.0, y: 40.0 };
//! #     assert_eq!(script::plan(anchor, 800, 600).unwrap().len(), 3);
//! #     assert!(script::plan(anchor, 200, 600).is_err());
//! # }
//! # mod script {
//! use super::{Action, Point};
//!
//! pub fn anchor_text() -> String { "搜尋".into() }
//!
//! pub fn plan(anchor: Point, width: u32, _: u32) -> Result<Vec<Action>, String> {
//!     let field = Point { x: anchor.x + 120.0, y: anchor.y };
//!     if field.x >= f64::from(width) { return Err("輸入框超出視窗".into()); }
//!     Ok(vec![Action::Click(field), Action::type_text("Rust"), Action::press_key("tab")])
//! }
//! # }
//! ```
//!
//! ## 背景派送
//!
//! 「已派送」表示服務已送出操作，實際行為由 App 決定。無法確認背景派送或視窗身分時會停止，
//! 不會自動重送。避免將密碼寫進腳本，原始碼與編譯結果可能留在本機快取。

mod bindings {
    wit_bindgen::generate!({ world: "targeted-input-script" });
}
#[doc(inline)]
pub use bindings::{Action, Point, WindowSelector};

impl Action {
    /// 送出一次按下與放開，可組合 `cmd`、`ctrl`、`alt`、`shift`。
    /// 例如 `"a"`、`"enter"`、`"cmd+shift+z"`。大寫名稱不會自動加入 Shift。
    ///
    /// 支援英文字母、數字、F1 至 F12、方向鍵（left/right/up/down）、
    /// tab、space、return、escape、backspace、delete、forward_delete、
    /// home、end、pageup、pagedown 和美式鍵盤無需 Shift 的標點。
    /// `delete` 和 `backspace` 向左刪除，`del` 和 `forward_delete` 向右刪除。
    /// 字面上的加號請使用 [`Self::type_text`]。整個快捷鍵字串最多 64 bytes。
    ///
    /// 部分 macOS App 透過選單處理快捷鍵。例如 `cmd+a` 需要 App 支援全選。
    /// 在沒有對應選單的背景視窗實測時，文字可能追加到原有內容。
    pub fn press_key(key: impl Into<String>) -> Self {
        Self::PressKey(key.into())
    }

    /// 送出非空的 Unicode 文字，整批合計最多 16 KiB。
    /// 目標視窗需事先聚焦到正確欄位，是否取代原有選取內容由 App 決定。
    /// 控制字元請改用 [`Self::press_key`] 送出對應按鍵。
    pub fn type_text(text: impl Into<String>) -> Self {
        Self::TypeText(text.into())
    }
}

impl From<Point> for Action {
    fn from(point: Point) -> Self {
        Self::Click(point)
    }
}

impl WindowSelector {
    /// 建立空條件。自動選窗時至少提供 [`Self::bundle_id`] 或 [`Self::app`]。
    pub fn new() -> Self {
        Self {
            bundle_id: None,
            app: None,
            title_contains: None,
        }
    }

    /// 指定完整 Bundle ID，例如 `com.brave.Browser`。用 `rustomation apps` 查詢。
    pub fn bundle_id(mut self, id: &str) -> Self {
        self.bundle_id = Some(id.into());
        self
    }

    /// 指定完整 App 名稱。所有已設定的條件必須同時成立。
    pub fn app(mut self, name: &str) -> Self {
        self.app = Some(name.into());
        self
    }

    /// 要求視窗標題包含此片段，區分大小寫。只能比對目前顯示的分頁標題。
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
