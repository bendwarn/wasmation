# Rustomation

用 Rust 寫點擊規則，在 Dioxus Desktop 裡編輯、預覽和執行。宿主把單一 `.rs` 編譯成 WASM 元件，用 Wasmtime 算出點位，再交給內嵌的 Cua Driver 操作指定視窗。第一版在 Apple Silicon Mac 上開發，預設使用模擬視窗。

## 安裝 CLI

在專案根目錄執行以下命令。若使用原始碼壓縮檔，請先解壓縮並進入含有 `Cargo.toml` 的目錄。需要 Rust 工具鏈和 Xcode Command Line Tools。首次建置要下載套件與固定版本的 Cua Driver。

```sh
rustup target add wasm32-wasip2
cargo install --path . --locked --no-default-features
rustomation --help
rustomation preview
rustomation run --demo
```

安裝後可從任意目錄使用 `rustomation`。只載入預先編譯好的 WASM 時可省略 `rustup target add`。省略安裝指令的 `--no-default-features` 會一併編入 Dioxus，使用 `rustomation gui` 或直接執行 `rustomation` 即可啟動桌面版。這是本機 Cargo 套件，依賴未上架的 Cua Git crates，尚未發布到 crates.io。

### 執行自己的腳本

```sh
rustomation build script/click_beast_grid.rs -o /tmp/grid.wasm
rustomation preview /tmp/grid.wasm --json
rustomation run /tmp/grid.wasm --demo
rustomation preview script/click_beast_grid.rs --image /path/to/weapon.png
```

`build` 驗證 WIT 後才會寫入輸出檔，預設與原始碼同名並改用 `.wasm` 副檔名。`preview` 和 `run` 都可以直接提供 `.rs` 或 `.wasm`，省略時使用內建的 18 格腳本。加上 `--json` 會將結果寫入標準輸出，進度與錯誤寫到標準錯誤。失敗會回傳非零結束碼。

### 查詢應用程式和視窗

用 `apps` 搜尋應用程式及 Bundle ID。查詢實際視窗標題需要「螢幕錄製」。

```sh
rustomation apps brv
rustomation apps brave --json
rustomation windows "brv 神姬"
rustomation windows "brv 神姬" --rust
```

搜尋忽略大小寫，允許依序跳字，也能以空格組合條件。每個詞都要命中應用程式名稱、Bundle ID 或視窗標題其中之一。完整相符優先，其次是前綴、連續片段、跳字。省略查詢文字會列出全部結果。若已有 fzf，可直接用 `rustomation windows | fzf --header-lines=1` 互動篩選。

`--rust` 只輸出 Rust 程式碼，不會修改腳本或執行點擊。有多筆時可用 `rustomation windows --id 1234 --rust` 指定本次想參考的視窗。產生的程式碼使用 Bundle ID，取不到才改用 App 全名。請把標題縮短成穩定且能區分視窗的片段，例如把以下函式貼到自己的 `.rs`。

```rust
pub fn target() -> WindowSelector {
    WindowSelector::new()
        .bundle_id("com.brave.Browser")
        .title_contains("神姬計劃X")
}
```

`WindowSelector` 已由腳本範本提供。也能直接寫 `WindowSelector::new().app("Brave Browser").title_contains("神姬計劃X")`。執行時 `bundle_id` 或 `app` 至少指定一個，採完整比對，`title_contains` 是選填的連續子字串。這些比對都區分大小寫，所有條件必須同時成立。只匹配目前顯示的視窗標題，無法核實網址或搜尋未選取的分頁。

```sh
rustomation preview my_script.rs --demo
rustomation preview my_script.rs
```

有 `target()` 時，第二行會預覽唯一符合的實際視窗。確認後使用 `rustomation run my_script.rs` 會重新查找並直接點擊。沒有符合的視窗或符合多個都會停止。手動指定 `--window` 可解決多筆相符的情形，指定的視窗仍須符合腳本條件。舊腳本及舊 WASM 沒有條件時，預覽預設模擬，執行必須指定 `--demo` 或 `--window`。

在桌面版按「重新整理」，搜尋後從選單選取視窗。右側預覽區會顯示可複製的程式碼。貼到編輯器後選「依腳本選窗 · 實際視窗」，按「預覽」核對目標。搜尋框只篩選選單，不會修改腳本條件。

### 先看腳本需要哪些權限

桌面版在開啟和修改 Rust 腳本時，會更新上方的「實際視窗權限」。已允許的項目會打勾，缺少的項目可直接點進系統設定。即使選擇模擬視窗，仍能預先看到實際操作的需求。返回 App 時會自動重查，也能按「重新檢查」。

| 工作 | 依據 | 需要的 macOS 桌面權限 |
|---|---|---|
| 編譯、模擬、用現有圖片預覽、查詢 App | 無需擷取或操作桌面 | 無 |
| 列出視窗、依 `target()` 選窗 | 讀取視窗標題 | 螢幕錄製 |
| 預覽實際視窗 | 擷取畫面並尋找 `anchor_text()` | 螢幕錄製 |
| 在實際視窗執行 | 定位後依 `plan()` 送出點擊 | 螢幕錄製、輔助使用 |

```sh
rustomation permissions script/click_beast_grid.rs
rustomation permissions script/click_beast_grid.rs --preview --json
rustomation permissions script/click_beast_grid.rs --demo
rustomation permissions /tmp/grid.wasm --json
```

給定腳本時，預設估算用它操作實際視窗的需求，無須選定視窗。這些指令不會執行腳本、要求授權或開啟設定頁。`--json` 的 `required` 列出需要的權限，`missing` 列出目前尚缺的項目。若 `callbacks_detected` 為 false，表示未完整辨識必要函式，不能把空清單當成可直接執行的保證。估算只處理範本支援的頂層 Rust 函式宣告，無法展開巨集或判定條件編譯結果。執行時宿主會依實際操作重查。

### 從終端機操作真實視窗

```sh
rustomation permissions
rustomation permissions --open accessibility
rustomation permissions --open screen-recording
rustomation windows --json
```

這台 Mac 的「輔助使用」權限頁名為「裝置控制和資料取用」，「螢幕錄製」權限頁名為「螢幕與系統錄音」。頁名可能隨 macOS 版本而不同。

macOS 可能把 CLI 權限歸在啟動它的終端機。可以用 `rustomation permissions --request` 觸發系統授權提示。允許螢幕錄製後，即可從 `windows` 結果取得目標 ID。以下的 `1234` 請替換成當下的視窗 ID。

```sh
rustomation preview --window 1234
```

確認點位後執行 `rustomation run --window 1234` 會直接點擊真實視窗。兩次 CLI 呼叫各自重新定位，不保留前一次預覽的狀態。執行時按 Ctrl+C 可中止，已送出的事件無法撤回。CLI 不接受同時指定 `--demo` 和 `--window`。

## 使用 Dioxus 桌面版

如果本機已經打包，直接開啟 `dist/Automation.app`。從 Git 建置時先安裝 Xcode Command Line Tools 和 Rust 工具鏈。本機驗證過 Rust 1.96.0。首次建置需要網路下載相依套件。

```sh
rustup target add wasm32-wasip2
cargo run --locked
```

1. 保持「模擬視窗」，直接按「預覽」。右側會在武器欄顯示 18 個點，底部顯示 `0 / 18`。
2. 按「模擬執行」，點位會依序變綠。中途按「停止」可取消後續操作。模擬模式不需要 macOS 桌面權限。
3. 將範例的 `ROWS: u32 = 3` 改成 `ROWS: u32 = 2`，按「更新預覽」。應只剩 12 個點，桌面程式不需重編。用「另存」保留修改，關閉 App 前記得存檔。

「開啟」可載入[格子點擊腳本](script/click_beast_grid.rs)，或符合 [click-script WIT](guest/wit/desktop.wit) 的 `.wasm` 元件。Rust 腳本需要 `anchor_text()` 和 `plan(...)`，一般只提供 `main()` 的程式無法直接使用。載入現成元件可以略過 Cargo。

## 操作實際視窗

1. 建議先執行 `./scripts/bundle-macos.sh`，固定從 `dist/Automation.app` 啟動。此腳本產生供本機測試的開發版，預設使用 ad hoc 簽章。可用環境變數 `CODESIGN_IDENTITY` 指定簽章身分。重編或改簽 App 可能需要重新授權。
2. 按權限列中缺少的「螢幕錄製 ↗」或「輔助使用 ↗」，在各自的系統設定頁允許 Automation。若未列出，按「＋」加入 `dist/Automation.app`。必要時重開 App。按「重新整理」後，在上方選擇目標視窗。修改腳本沿用宿主的權限。
3. 先用「預覽」核對截圖和點位。範例用「武器」中心左移 60、下移 245 像素作為第一格，間距為 249 像素。這些數值取自原本的畫面比例，改變縮放後需要重新校準。
4. **「執行點擊」會直接操作選定的真實視窗。** 未曾預覽時可直接執行。有預覽後再修改程式或更換目標，需先更新預覽。執行時會重新定位，若視窗身分改變或點位變動超過 1 像素就停止並顯示新計畫。

只要求背景派送。視窗失效、座標越界或結果不明時會停止，不會自動重試或改用前景點擊。已送出的事件無法撤回。當 Cua 無法提供確定結果，宿主用點擊附近的影像變化作為輔助判斷，動畫也可能造成誤判。**Brave 真實視窗的背景點擊尚待驗證。**

## 腳本與資料

- 只執行自己信任的程式碼。編譯會呼叫本機的 Cargo 和 rustc，原始碼在編譯時可使用 Rust 的檔案讀取巨集。WASM 的執行限制從載入元件才開始生效。
- 宿主只傳入文字中心和截圖尺寸，每次使用新的 Wasmtime Store。每個線性記憶體上限 32 MiB，每次執行有 500 萬單位的 fuel。點位必須落在畫面內，最多 256 個，不可重複。
- 編譯時使用的原始碼副本、建置目錄與成功載入的 WASM 快取位於 `~/Library/Caches/dev.bendwarn.automation/`。本機截圖、建置結果和 App 不納入 Git。

## 開發驗證

以下命令都不會點擊實際視窗。最後一行需要自行提供包含「武器」文字的本機圖片。

```sh
cargo test --locked
cargo test --locked --no-default-features
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo run --locked -- preview
cargo run --locked -- run --demo
cargo run --locked -- preview --image /path/to/weapon.png
```

詳細的循序圖、流程圖、權限和技術選型見[架構文件](WASM_DESKTOP_AUTOMATION.md)。Swift 原始碼保留在 Git 的 `330393f`。目前由 [Rust 版 Vision 辨識](src/vision.rs) 取得「武器」的中心，腳本選取目前分頁的 18 格，包含幻獸或飾品分頁。腳本不會按下「確定」。
