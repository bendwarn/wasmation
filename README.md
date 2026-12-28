# Rustomation

用 Rust 編排點擊、按鍵、快捷鍵和文字輸入，在 Dioxus Desktop 裡編輯、預覽和執行。宿主把單一 `.rs` 編譯成 WASM 元件，用 Wasmtime 算出操作順序，透過本機 Unix socket 交給 **Rustomation Service**，由服務內的 Cua Driver 操作指定視窗。CLI 和 Dioxus 共用服務的 macOS 授權。第一版在 Apple Silicon Mac 上開發。

**「背景執行」和 `rustomation run` 都會操作真實視窗。** 內建腳本會尋找標題包含「神姬計劃X」的 Brave 視窗。第一次使用請先看[桌面版授權及點位核對](#使用-dioxus-桌面版)。只想檢查點位時，用「預覽」或 `rustomation preview`。

## 安裝 CLI

在專案根目錄執行以下命令。需要 Rust 工具鏈和 Xcode Command Line Tools。首次建置要下載套件與固定版本的 Cua Driver。

```sh
rustup target add wasm32-wasip2
./scripts/install-service.sh
cargo install --path . --locked --no-default-features --bin rustomation
./scripts/trust-client.sh "$(command -v rustomation)"
rustomation --help
rustomation permissions
```

安裝後可從任意目錄使用 `rustomation`。只載入預先編譯好的 WASM 時可省略 `rustup target add`。省略安裝指令的 `--no-default-features` 會一併編入 Dioxus，使用 `rustomation gui` 或直接執行 `rustomation` 即可啟動桌面版。這是本機 Cargo 套件，依賴未上架的 Cua Git crates，尚未發布到 crates.io。

### 管理服務

首次由用戶端操作桌面時，會透過 macOS 啟動 `~/Applications/Rustomation Service.app`，也可手動啟動。服務在目前的登入階段運作，沒有新增登入項目。編譯和本機圖片預覽不需啟動服務。GUI 關閉後，可以從 CLI 管理已交給服務的工作。

| 命令 | 效果 |
| --- | --- |
| `rustomation service start` | 啟動服務，若已執行則取得狀態 |
| `rustomation service status --json` | 查詢本次服務啟動後目前或最後一項工作的進度，不啟動服務 |
| `rustomation service stop` | 取消目前的工作，保留服務。已派送的輸入無法撤回 |
| `rustomation service shutdown` | 結束閒置服務。若有工作正在執行，先停止工作 |

**用戶端信任範圍**　服務用 macOS 提供的 UID 和程序 ID 取得對端執行檔路徑，僅接受同一位使用者且路徑列在 `~/.rustomation/clients` 的用戶端。每行一個完整路徑，移除對應行可拒絕後續連線。重新安裝至相同路徑會繼承信任。這種做法適用於自己管理的開發機，無法防止同帳戶程式替換執行檔或改寫清單。只加入自有、受信任的獨立執行檔，不要加入通用直譯器。其他語言也可直接呼叫 CLI 加 `--json`，或實作[服務協定](WASM_DESKTOP_AUTOMATION.md#本機服務協定)。

### 執行自己的腳本

```sh
rustomation build script/click_beast_grid.rs -o /tmp/grid.wasm
rustomation preview /tmp/grid.wasm --json
rustomation preview script/click_beast_grid.rs --image /path/to/weapon.png
```

第二行會擷取腳本指定的視窗，需要螢幕錄製權限。第三行只讀取指定的本機截圖，不查詢視窗，也不會送出點擊。

`build` 驗證 WIT 後才會寫入輸出檔，預設與原始碼同名並改用 `.wasm` 副檔名。`preview` 和 `run` 都可以直接提供 `.rs` 或 `.wasm`，省略時使用內建的 18 格腳本。加上 `--json` 會將結果寫入標準輸出，進度與錯誤寫到標準錯誤。失敗會回傳非零結束碼。

### Rust 腳本 API 與鍵盤範例

在專案根目錄產生並開啟 **rustdoc**。文件首頁提供 `target()`、`anchor_text()` 和 `plan()` 的用法，並可搜尋 `Action`、`Point` 和 `WindowSelector`。

```sh
cargo doc --manifest-path guest/Cargo.toml --locked --no-deps --open
```

[鍵盤範例](script/keyboard.rs) 會輸入 `Rust`，用 Shift + ← 選取最後一個字母，再按 → 取消選取，最後輸入 ` 測試`。請先在測試視窗聚焦空白文字欄位，查出視窗 ID 後替換下方的 `1234`。

```sh
rustomation windows
rustomation preview script/keyboard.rs --window 1234 --json
# 確認視窗與文字欄位後再執行，這一步會實際輸入文字
rustomation run script/keyboard.rs --window 1234
```

| Rust 操作 | 說明 |
| --- | --- |
| `Action::press_key("tab")` | 按下並放開單鍵，例如 `enter`、`left`、`f1`。 |
| `Action::press_key("cmd+shift+z")` | 快捷鍵含一個主鍵，可搭配 `cmd`、`ctrl`、`alt` 和 `shift`。 |
| `Action::type_text("中文 + Rust")` | 送出 Unicode 文字，整批上限 16 KiB。換行、Tab 等控制字元要分開用按鍵送出。 |
| `Action::Click(point)` | 點擊指定像素。計畫中含點擊時須提供 `anchor_text()`。 |

使用 `use super::{Action, Point};` 並讓 `plan(...)` 回傳 `Result<Vec<Action>, String>` 即能混用以上操作。每批 1 至 256 步，會先檢查完整計畫再派送。既有純點擊腳本仍能回傳 `Result<Vec<Point>, String>`，舊版 WASM 也可直接載入。已安裝舊服務時，請先依[服務更新步驟](#更新與授權排查)更新一次。

**鍵盤送到目標視窗當下有焦點的欄位。** 純鍵盤腳本可以省略 `anchor_text()`，仍會核對視窗及截圖大小。服務回報「已派送」時，App 仍可能忽略按鍵或改變焦點。例如背景視窗沒有提供「全選」選單時，`cmd+a` 可能沒有選取文字，後續輸入就會追加到原有內容。

預覽與 CLI 結果只列出輸入字數，`--json` 的 `actions` 保留順序，`completed` 統計已派送步數，`clicks` 只計點擊。原始碼與編譯快取可能保留文字，請勿寫入密碼。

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
rustomation preview my_script.rs
```

有 `target()` 時，預覽會尋找唯一符合的實際視窗。找不到或同時找到多個就會停止。可以用 `--window` 指定其中一個，該視窗仍須符合腳本條件。沒有 `target()` 的腳本或舊版 WASM 需要手動選窗，CLI 請指定 `--window ID`。用 `--image` 預覽圖片時不適用選窗條件。

在桌面版按「重新整理」，搜尋後從選單選取視窗。右側預覽區會顯示可複製的程式碼。貼到編輯器後選「依腳本選窗 · target()」，按「預覽」核對目標。搜尋框只篩選選單，不會修改腳本條件。

### 先看腳本需要哪些權限

桌面版在開啟和修改 Rust 腳本時，會更新上方的「實際視窗權限」。已允許的項目會打勾，缺少的項目可直接點進系統設定。若預覽因權限不足而中止，權限列會先顯示這次預覽所缺的項目。返回 App 時會自動重查，也能按「重新檢查」。

| 工作 | 依據 | 需要的 macOS 桌面權限 |
|---|---|---|
| 編譯、用現有圖片預覽、查詢 App | 無需擷取或操作桌面 | 無 |
| 列出視窗、依 `target()` 選窗 | 讀取視窗標題 | 螢幕錄製 |
| 預覽實際視窗 | 擷取畫面，有 `anchor_text()` 時才定位 | 螢幕錄製 |
| 在實際視窗執行 | 依 `plan()` 送出點擊、按鍵或文字 | 螢幕錄製、輔助使用 |

```sh
rustomation permissions script/click_beast_grid.rs
rustomation permissions script/click_beast_grid.rs --preview --json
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

在 macOS 設定中選擇 **Rustomation Service.app**。可以用 `rustomation permissions --request` 觸發系統授權提示。允許螢幕錄製後，即可從 `windows` 結果取得目標 ID。以下的 `1234` 請替換成當下的視窗 ID。

```sh
rustomation preview --window 1234
```

確認點位後執行 `rustomation run --window 1234`，或使用腳本自動選窗的 `rustomation run my_script.rs`，會直接點擊真實視窗。兩次 CLI 呼叫各自重新定位，不保留前一次預覽的狀態。執行時按 Ctrl+C 可中止，已送出的事件無法撤回。舊版的 `--demo` 參數會報錯退出。

## 使用 Dioxus 桌面版

如果已經打包，直接開啟 `dist/service/Rustomation.app`。從原始碼建置需要 Xcode Command Line Tools 和 Rust 工具鏈。本機驗證過 Rust 1.96.0。首次建置需要網路下載相依套件。

```sh
rustup target add wasm32-wasip2
./scripts/bundle-macos.sh
open dist/service/Rustomation.app
```

打包腳本會安裝缺少的服務、登記桌面版和同目錄的 `dist/service/rustomation`，並保留舊版 `dist/Rustomation.app`。首次遷移請使用 `dist/service/` 內的版本。若從開發目錄直接啟動，可先執行 `cargo build --locked --bin rustomation`，再執行 `./scripts/trust-client.sh target/debug/rustomation`。

### 在系統設定中開啟哪個開關

在「隱私權與安全性」中，兩項都選 **Rustomation Service.app**。這是獨立的服務，Bundle ID 為 `dev.bendwarn.rustomation.service`。舊 App、終端機和編輯器的授權不會移轉。

| App 按鈕 | 這台 Mac 的設定頁 | 用途 |
| --- | --- | --- |
| 螢幕錄製 ↗ | 螢幕與系統錄音的上半部 | 取得視窗、預覽和定位，下半部僅限系統錄音 |
| 輔助使用 ↗ | 裝置控制和資料取用 | 將背景點擊送到指定視窗 |

清單沒有服務時，按「＋」並用 ⌘⇧G 輸入 `~/Applications/Rustomation Service.app`，選取後按「打開」。依系統提示驗證。若要重新啟動，確認服務閒置後依序執行以下指令。回到編輯器按「重新檢查」。

```sh
rustomation service shutdown
rustomation service start
rustomation permissions --json
```

### 更新與授權排查

一般重建 CLI 或桌面版時，安裝腳本會保留已安裝的服務。只有要更新服務程式時，才在服務退出後執行 `./scripts/install-service.sh --update`。在有合適的簽章憑證時可指定 `CODESIGN_IDENTITY`。預設使用 ad hoc 簽章，服務重編後可能需要重新授權，即使 Bundle ID 相同也可能發生。

若開關已開啟但重新啟動服務後仍缺少權限，請只移除失效設定頁中的舊服務，再用「＋」加入上述固定路徑。以 `rustomation permissions --json` 回報為準。若兩項都是 `true`，請保留授權並檢查視窗條件、畫面定位或服務錯誤。

### 核對與點擊格子

1. 在 Brave 顯示「神姬計劃X」的背包格子頁，保持「武器」標籤可見。保留「依腳本選窗 · target()」，或按「重新整理」指定目標視窗。
2. 按「預覽」，核對視窗、目前分頁和 6 × 3 個編號。第一格在「武器」中心左移 60、下移 245 像素處，格距 249 像素。變更縮放後若標記偏移，請先重新校準。
3. 第一次只想測試左上角那一格，可先在編輯器把 `ROWS` 和 `COLUMNS` 都改成 `1`，按「更新預覽」確認只有一個點。按「範例」或重新啟動 App 會載入原始 18 格腳本。若需要重啟，請先用「另存」保留修改，重啟後再開啟單格檔。
4. **「背景執行」會直接操作目前目標。** 未曾預覽也能執行。預覽後若修改腳本或切換目標，請先更新預覽。執行時會重新定位，若視窗身分改變或點位變動超過 1 像素就停止並顯示新計畫。中途可按「停止」。範例不會按遊戲的「確定」。

「開啟」可載入[格子點擊腳本](script/click_beast_grid.rs)、[鍵盤腳本](script/keyboard.rs) 或符合 [WIT](guest/wit/desktop.wit) 的 `.wasm` 元件。Rust 腳本需要 `plan(...)`，一般只提供 `main()` 的程式無法直接使用。用「另存」保留修改。載入現成元件可以略過 Cargo。

### 一邊工作一邊執行

1. 把遊戲放在獨立的 Brave 視窗，讓遊戲分頁保持選取。可以用其他 App 蓋住遊戲，請保持遊戲視窗在目前的 macOS 桌面上，避免縮小、移動、切分頁或變更縮放。
2. 核對預覽後按「背景執行」。預設勾選「執行時縮小」，通過檢查且 Rustomation 還在前景時，編輯器會縮到 Dock。取消勾選可留在原處看進度。兩種情況都使用相同的背景點擊。
3. Dock 圖示會顯示進度，例如 `3/18`。切回 Rustomation 可以按「停止」。在其他 App 工作時，完成顯示 ✓，失敗顯示 !，編輯器不會自動跳回前景。服務收到整批操作後，即使退出編輯器也會繼續。若還在編譯或預覽，退出會取消尚未提交的工作。可用 `rustomation service stop` 取消已提交的工作。

宿主只請求 Cua 將操作送到指定視窗，不會改用全域輸入或移動系統游標。Cua 處理 Chromium 視窗時仍可能短暫切換鍵盤焦點。因此宿主會在按住修飾鍵、按住滑鼠、打字或捲動時等候。操作停下約 350 毫秒後，重新核對視窗和定位點才繼續。單純移動游標不會暫停。這些檢查只取得按鍵活動時間、修飾鍵與滑鼠按鈕狀態，不讀取輸入文字。

手動切回目標 App 可以繼續執行。服務會保留背景派送方式。視窗失效、重新定位發現偏移或派送方式不明時，服務會停止後續操作，不會自動重試。已送出的事件無法撤回。Cua 未能直接確認點擊結果時，用點位附近的影像變化輔助判斷，動畫可能造成誤判。

CLI 的 `run` 也會避開手動輸入。若要讓終端機立即回到提示字元，可在 shell 用 `&` 執行，並將輸出寫到檔案。以下命令會**實際點擊**已核對的腳本目標。

```sh
rustomation run my_script.rs --json >run.json 2>run.log &
```

## 腳本與資料

- 只執行自己信任的程式碼。編譯會呼叫本機的 Cargo 和 rustc，原始碼在編譯時可使用 Rust 的檔案讀取巨集。WASM 的執行限制從載入元件才開始生效。
- 宿主只傳入文字中心和截圖尺寸，每次使用新的 Wasmtime Store。每個線性記憶體上限 32 MiB，每次執行有 500 萬單位的 fuel。點位必須落在畫面內，最多 256 個，不可重複。
- 編譯時使用的原始碼副本、建置目錄與成功載入的 WASM 快取位於 `~/Library/Caches/dev.bendwarn.rustomation/`。本機截圖、建置結果和 App 不納入 Git。

## 開發驗證

以下命令都不會點擊實際視窗。最後一行需要自行提供包含「武器」文字的本機圖片。

```sh
cargo test --locked
cargo test --manifest-path guest/Cargo.toml --locked --doc
cargo test --locked --no-default-features
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo clippy --locked --manifest-path guest/Cargo.toml --target wasm32-wasip2 -- -D warnings
rustomation permissions script/click_beast_grid.rs --preview
cargo run --locked -- preview --image /path/to/weapon.png
```

詳細的循序圖、流程圖、權限和技術選型見[架構文件](WASM_DESKTOP_AUTOMATION.md)。Swift 原始碼保留在 Git 的 `330393f`。目前由 [Rust 版 Vision 辨識](src/vision.rs) 取得「武器」的中心，腳本選取目前分頁的 18 格，包含幻獸或飾品分頁。腳本不會按下「確定」。
