# Rustomation

用 Rust 寫點擊規則，在 Dioxus Desktop 裡編輯、預覽和執行。宿主把單一 `.rs` 編譯成 WASM 元件，用 Wasmtime 算出點位，再交給內嵌的 Cua Driver 操作指定視窗。第一版在 Apple Silicon Mac 上開發。

**「背景執行」和 `rustomation run` 都會操作真實視窗。** 內建腳本會尋找標題包含「神姬計劃X」的 Brave 視窗。第一次使用請先看[桌面版授權及點位核對](#使用-dioxus-桌面版)。只想檢查點位時，用「預覽」或 `rustomation preview`。

## 安裝 CLI

在專案根目錄執行以下命令。若使用原始碼壓縮檔，請先解壓縮並進入含有 `Cargo.toml` 的目錄。需要 Rust 工具鏈和 Xcode Command Line Tools。首次建置要下載套件與固定版本的 Cua Driver。

```sh
rustup target add wasm32-wasip2
cargo install --path . --locked --no-default-features
rustomation --help
rustomation permissions
```

安裝後可從任意目錄使用 `rustomation`。只載入預先編譯好的 WASM 時可省略 `rustup target add`。省略安裝指令的 `--no-default-features` 會一併編入 Dioxus，使用 `rustomation gui` 或直接執行 `rustomation` 即可啟動桌面版。這是本機 Cargo 套件，依賴未上架的 Cua Git crates，尚未發布到 crates.io。

### 執行自己的腳本

```sh
rustomation build script/click_beast_grid.rs -o /tmp/grid.wasm
rustomation preview /tmp/grid.wasm --json
rustomation preview script/click_beast_grid.rs --image /path/to/weapon.png
```

第二行會擷取腳本指定的視窗，需要螢幕錄製權限。第三行只讀取指定的本機截圖，不查詢視窗，也不會送出點擊。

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
| 預覽實際視窗 | 擷取畫面並尋找 `anchor_text()` | 螢幕錄製 |
| 在實際視窗執行 | 定位後依 `plan()` 送出點擊 | 螢幕錄製、輔助使用 |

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

macOS 可能把 CLI 權限歸在啟動它的終端機。可以用 `rustomation permissions --request` 觸發系統授權提示。允許螢幕錄製後，即可從 `windows` 結果取得目標 ID。以下的 `1234` 請替換成當下的視窗 ID。

```sh
rustomation preview --window 1234
```

確認點位後執行 `rustomation run --window 1234`，或使用腳本自動選窗的 `rustomation run my_script.rs`，會直接點擊真實視窗。兩次 CLI 呼叫各自重新定位，不保留前一次預覽的狀態。執行時按 Ctrl+C 可中止，已送出的事件無法撤回。舊版的 `--demo` 參數會報錯退出。

## 使用 Dioxus 桌面版

如果已經打包，直接開啟 `dist/Rustomation.app`。從原始碼建置需要 Xcode Command Line Tools 和 Rust 工具鏈。本機驗證過 Rust 1.96.0。首次建置需要網路下載相依套件。

```sh
rustup target add wasm32-wasip2
./scripts/bundle-macos.sh
open dist/Rustomation.app
```

### 在系統設定中開啟哪個開關

按 App 上方的權限按鈕，在「隱私權與安全性」中找 **Rustomation** 那一列，打開右側開關。只做預覽時只需第一項。

| App 按鈕 | 這台 Mac 的設定頁 | 要打開的開關 |
|---|---|---|
| 螢幕錄製 ↗ | 螢幕與系統錄音 | 上半部「螢幕與系統錄音」的 Rustomation.app。下半部「僅限系統錄音」只允許音訊。 |
| 輔助使用 ↗ | 裝置控制和資料取用 | Rustomation.app |

如果清單中沒有 Rustomation，按「＋」，用 ⌘⇧G 輸入專案內 `dist/Rustomation.app` 的完整路徑，加入後打開開關。回到 App 按「重新檢查」，若 macOS 提示需要重新開啟，請照提示操作。

這版使用新的 Bundle ID `dev.bendwarn.rustomation`。即使已授權舊版，也請核對這兩項。只改腳本可沿用宿主的權限。打包腳本預設使用 ad hoc 簽章，可設定 `CODESIGN_IDENTITY` 指定簽章身分。重編或改簽 App 後可能需要重新授權。

### 開關已開啟但 App 仍顯示操作中止

先看 App 底部的錯誤訊息。若「重新檢查」後兩項都打勾，請依選窗或定位錯誤排查，保留現有授權。CLI 與桌面 App 使用的授權身分可能不同。

若系統開關已開、重新啟動後 App 仍回報缺少權限，尤其是重新打包後，舊授權可能只符合先前版本的簽章。打包腳本會比對舊版的[程式碼身分要求](https://developer.apple.com/documentation/xcode/creating-distribution-signed-code-for-the-mac/)，不相符時會提醒，不會修改系統授權。

1. 儲存腳本並退出 Rustomation。在有問題的設定頁中選取舊的 Rustomation.app，按「−」移除。也可以用 [Apple 的 tccutil](https://developer.apple.com/documentation/xcode/resetting-access-to-protected-resources-in-macos) 重設下方對應的單一權限。只執行需要重設的那行。
2. 在該頁按「＋」加入目前的 `dist/Rustomation.app` 並開啟。兩項都缺少就分別加入兩頁。
3. 重新啟動同一份 App，按「重新檢查」確認打勾，再按「預覽」。預覽不會送出點擊。

```sh
# 輔助使用
tccutil reset Accessibility dev.bendwarn.rustomation
# 螢幕錄製
tccutil reset ScreenCapture dev.bendwarn.rustomation
```

### 核對與點擊格子

1. 在 Brave 顯示「神姬計劃X」的背包格子頁，保持「武器」標籤可見。保留「依腳本選窗 · target()」，或按「重新整理」指定目標視窗。
2. 按「預覽」，核對視窗、目前分頁和 6 × 3 個編號。第一格在「武器」中心左移 60、下移 245 像素處，格距 249 像素。變更縮放後若標記偏移，請先重新校準。
3. 第一次只想測試左上角那一格，可先在編輯器把 `ROWS` 和 `COLUMNS` 都改成 `1`，按「更新預覽」確認只有一個點。按「範例」或重新啟動 App 會載入原始 18 格腳本。若需要重啟，請先用「另存」保留修改，重啟後再開啟單格檔。
4. **「背景執行」會直接操作目前目標。** 未曾預覽也能執行。預覽後若修改腳本或切換目標，請先更新預覽。執行時會重新定位，若視窗身分改變或點位變動超過 1 像素就停止並顯示新計畫。中途可按「停止」。範例不會按遊戲的「確定」。

「開啟」可載入[格子點擊腳本](script/click_beast_grid.rs)，或符合 [click-script WIT](guest/wit/desktop.wit) 的 `.wasm` 元件。Rust 腳本需要 `anchor_text()` 和 `plan(...)`，一般只提供 `main()` 的程式無法直接使用。用「另存」保留修改。載入現成元件可以略過 Cargo。

### 一邊工作一邊執行

1. 把遊戲放在獨立的 Brave 視窗，讓遊戲分頁保持選取。可以用其他 App 蓋住遊戲，請保持遊戲視窗在目前的 macOS 桌面上，避免縮小、移動、切分頁或變更縮放。
2. 核對預覽後按「背景執行」。預設勾選「執行時縮小」，通過檢查且 Rustomation 還在前景時，編輯器會縮到 Dock。取消勾選可留在原處看進度。兩種情況都使用相同的背景點擊。
3. Dock 圖示會顯示進度，例如 `3/18`。切回 Rustomation 可以按「停止」。在其他 App 工作時，完成顯示 ✓，失敗顯示 !，編輯器不會自動跳回前景。退出 Rustomation 會結束這次工作。

宿主只請求 Cua 將點擊送到指定視窗，不會改用全域點擊或移動系統游標。Cua 處理 Chromium 視窗時仍可能短暫切換鍵盤焦點。因此宿主會在按住修飾鍵、按住滑鼠、打字或捲動時等候。操作停下約 350 毫秒後，重新核對視窗和定位點才繼續。單純移動游標不會暫停。這些檢查只取得按鍵活動時間、修飾鍵與滑鼠按鈕狀態，不讀取輸入文字。

目標 App 在點擊後意外切到前景、視窗失效、定位偏移或派送結果不明時，宿主會停止後續點擊，不會自動重試。已送出的事件無法撤回。Cua 未能直接確認點擊結果時，用點位附近的影像變化輔助判斷，動畫可能造成誤判。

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
cargo test --locked --no-default-features
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo clippy --locked --manifest-path guest/Cargo.toml --target wasm32-wasip2 -- -D warnings
cargo run --locked -- permissions script/click_beast_grid.rs --preview
cargo run --locked -- preview --image /path/to/weapon.png
```

詳細的循序圖、流程圖、權限和技術選型見[架構文件](WASM_DESKTOP_AUTOMATION.md)。Swift 原始碼保留在 Git 的 `330393f`。目前由 [Rust 版 Vision 辨識](src/vision.rs) 取得「武器」的中心，腳本選取目前分頁的 18 格，包含幻獸或飾品分頁。腳本不會按下「確定」。
