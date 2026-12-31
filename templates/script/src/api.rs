use super::{Action, Drag, Point, Scroll, ScrollDirection, ValueEdit, WindowSelector};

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

    /// 對 `at` 下方的控制項送出 1 至 50 格滾輪輸入。
    /// 背景 Chromium 與 Electron 視窗可能拒絕捲動。
    pub fn scroll(at: Point, direction: ScrollDirection, amount: u8) -> Self {
        Self::Scroll(Scroll {
            at,
            direction,
            amount,
        })
    }

    /// 用左鍵在同一視窗內直線拖曳，例如移動支援背景輸入的原生滑桿。
    /// 實際拖放行為由 App 決定。
    pub fn drag(start: Point, end: Point) -> Self {
        Self::Drag(Drag { start, end })
    }

    /// 用精確的無障礙名稱或 AXIdentifier 設定原生文字欄位、滑桿或步進器。
    /// 每次派送前，背景服務會在綁定視窗重新尋找唯一的元素，並要求 Cua 確認新值。
    /// 空字串可清空文字欄位。設值與輸入文字共用整批 16 KiB 的上限。
    pub fn set_value(element: impl Into<String>, value: impl Into<String>) -> Self {
        Self::SetValue(ValueEdit {
            element: element.into(),
            value: value.into(),
        })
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

    /// 指定完整 Bundle ID，例如 `com.brave.Browser`。用 `cua-driver call list_apps` 查詢。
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
