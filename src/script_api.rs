#![doc = concat!(
    r#"# Rustomation 腳本 API

每個腳本是一個 Rust 檔案。CLI 以 `wasm32-wasip2` 編譯腳本，再透過 Wasmtime 呼叫
[選窗](#選窗)、[定位](#定位) 和 [規劃](#規劃) 函式。預覽會執行規劃，
`rustomation run` 會把操作計畫交給本機背景服務（Rustomation Service）。

腳本以 `use super::{Action, Point};` 匯入型別。
[`WindowSelector`] 已在腳本範圍內，可以直接使用。

| 需求 | API |
| --- | --- |
| 指定來源 App 和標題 | [`WindowSelector::new`]、[`WindowSelector::bundle_id`]、[`WindowSelector::app`]、[`WindowSelector::title_contains`] |
| 點擊或雙擊截圖上的像素 | `anchor_text()` 或 `anchor_image()` 搭配 [`Point`]、[`Action::Click`]、[`Action::DoubleClick`] |
| 在視窗內捲動或拖曳 | [`Action::scroll`]、[`Action::drag`] |
| 按單鍵或快捷鍵 | [`Action::press_key`] |
| 輸入中文、英文或符號 | [`Action::type_text`] |
| 替換原生控制項的值 | [`Action::set_value`] |

實際視窗預覽需要 CuaDriver.app 的「螢幕錄製」，執行還需「輔助使用」。
用 `rustomation permissions keyboard.rs` 檢查。

## 鍵盤範例

先以 `cua-driver call list_windows` 取得視窗 ID，並讓要接收文字的輸入欄位取得焦點。
將下列內容存為 `keyboard.rs`。預覽時只顯示輸入字數，不會送出按鍵。

```rust
# use rustomation::script_api::{Action, Point};
# fn main() { assert_eq!(script::plan(Point { x: 0.0, y: 0.0 }, 800, 600).unwrap().len(), 4); }
# mod script {
"#,
    include_str!("../docs/examples/keyboard.rs"),
    r#"# }
```

```sh
cua-driver call list_windows '{"on_screen_only":true}'
rustomation preview keyboard.rs --window 1234 --json
# 核對視窗與輸入欄位後才執行
rustomation run keyboard.rs --window 1234
```

## 選窗

`pub fn target() -> WindowSelector` 可省略，省略時需用 `--window` 指定實際視窗。
自動選窗要求唯一符合的視窗，每項條件須為非空白字串，最多 4096 bytes。
以 `rustomation windows "brv" --rust` 產生條件。手動指定的視窗也必須符合已宣告的條件。

## 定位

`pub fn anchor_text() -> String` 指定要尋找的文字，必須非空白且最多 256 bytes。
使用實際視窗時，背景服務會先在可用的無障礙元素中查找文字，再視需要使用 OCR。
使用 `preview --image` 時，CLI 直接用 OCR 辨識本機圖片。找不到文字會停止。

`pub fn anchor_image() -> Vec<u8>` 回傳參考 PNG 的位元組。請使用含有明暗差異的截圖裁片，
檔案須在 64 KiB 以內，寬高各最多 256 像素。先比對原始倍率，找不到才將截圖縮半後重試。
定位點為匹配區域的中心，一律換算成原始截圖像素。多處分數太接近時會停止。
此函式適用於本機圖片預覽和實際視窗的預覽及執行。
操作實際視窗時，CLI 和背景服務都需要支援圖像定位的版本。

單檔 Rust 腳本可把 PNG 位元組寫成 `vec![...]`。以下指令讀取 `reference.png` 並印出可貼入腳本的函式。

```sh
bun -e 'const bytes = await Bun.file(process.argv[1]).bytes(); console.log("pub fn anchor_image() -> Vec<u8> { vec![" + bytes.join(", ") + "] }")' reference.png
```

文字與圖像定位擇一。只用鍵盤或無障礙元素名稱的腳本可以省略定位函式，此時 `anchor` 為原點。
畫面尺寸仍由實際截圖取得。

## 規劃

`plan(anchor: Point, width: u32, height: u32)` 接收定位中心和截圖寬高，單位均為像素。
`plan` 必須回傳 1 至 256 個有序操作，或以 `Err(String)` 說明停止原因。
舊的 `Result<Vec<Point>, String>` 仍可用於純點擊。點擊、雙擊、捲動和拖曳需要文字或圖像定位，
座標必須在截圖內。同一位置的點擊和雙擊只能安排一次。
下例在 Brave 中選擇標題含「測試表單」的視窗，先點「搜尋」標籤右方的輸入框，再輸入文字。距離需依實際畫面校準。

```rust
# use rustomation::script_api::{Action, Point, WindowSelector};
# fn main() {
#     let anchor = Point { x: 100.0, y: 40.0 };
#     assert_eq!(script::plan(anchor, 800, 600).unwrap().len(), 3);
#     assert!(script::plan(anchor, 200, 600).is_err());
# }
# mod script {
# use super::WindowSelector;
"#,
    include_str!("../docs/examples/form.rs"),
    r#"# }
```

## 背景派送

「已派送」表示服務已送出操作，實際行為由 App 決定。無法確認背景派送或視窗身分時會停止，
不會自動重送。避免將密碼寫進腳本，原始碼與編譯結果可能留在本機快取。
"#,
)]

#[doc(inline)]
pub use crate::{
    planner::{Action, Drag, Point, Scroll, ScrollDirection, ValueEdit},
    selector::WindowSelector,
};

mod methods {
    include!("../templates/script/src/api.rs");
}
