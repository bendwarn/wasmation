# 人話

[English](README.en.md)

CuaDriver 只接收 json 作為指令，本 repo 目標為扮演橋梁，讓任何可編譯成 wasm 的程式都能操縱 CuaDriver，不用再勞煩 AI。

讓凱薩的歸凱薩！

# wasmation

用 CLI 編譯、預覽與執行 wasm 自動化腳本，讓指定的 macOS 視窗接收滑鼠動作、按鍵、文字輸入和欄位設值。

## 安裝

目前已在 Apple Silicon Mac 上驗證。從原始碼安裝需要透過 rustup 安裝的 Rust 工具鏈，以及 Xcode Command Line Tools（`xcode-select --install`）。以下命令在專案根目錄執行。

編譯 `.rs` 腳本需要 WASM 目標。只使用已編譯的 `.wasm` 元件時可省略這一步。

```sh
rustup target add wasm32-wasip2
```

### 安裝 CLI 與背景服務

```sh
cargo install --path . --locked
rustomation service install
rustomation --help
```

Cargo 安裝 CLI 與背景服務執行檔。`rustomation service install` 會組裝服務 App，預設採用本機 ad hoc 簽章，並登記目前的 CLI 路徑。

### macOS 權限

列出或預覽實際視窗需要「螢幕錄製」，執行時還需要「輔助使用」。請先將官方 Cua Driver 安裝到 `/Applications/CuaDriver.app`。用 `cua-driver permissions grant` 開啟授權引導，將權限授予 `CuaDriver.app`。 [Cua Driver 安裝指南](https://cua.ai/docs/cua-driver/quickstart)

用 `cua-driver permissions status --json` 確認背景服務和系統授權。用 `rustomation permissions my_script.rs` 檢查特定腳本所需的權限。

編譯和使用本機圖片預覽不需要 Cua Driver 或桌面權限。

查權限及操作實際視窗時，Rustomation 會在需要時於背景啟動 Cua Driver 並等候連線。首次使用或權限遭撤銷時，請完成 macOS 授權引導。

## 使用說明

**`rustomation run` 會操作實際視窗。** 請先預覽並核對目標視窗與操作順序。鍵盤輸入會送到目標視窗目前聚焦的欄位，已送出的操作無法撤回。

### 使用 CLI

以下範例使用專案內的鍵盤腳本。先在測試視窗聚焦空白文字欄位，再把 `1234` 換成 Cua Driver 回報的 `window_id`。

```sh
cua-driver call list_windows '{"on_screen_only":true}'
rustomation preview templates/script/src/script.rs --window 1234
```

核對預覽後，在同一個測試視窗執行。腳本會輸入 `Rustomation`。按 Ctrl+C 可停止後續操作。

```sh
rustomation run templates/script/src/script.rs --window 1234
```

CLI 會隱藏 Cua 的自動化游標，並把操作送到指定視窗。執行中可切到目標視窗。若正在使用鍵盤或滑鼠，腳本會等操作暫停後核對同一個視窗再繼續。畫面定位真的改變時會停止。進度中的「已派送」表示 Cua 已送出操作，畫面可以沒有變化。

| 需求 | 命令 |
| --- | --- |
| 用本機截圖預覽 | `rustomation preview my_script.rs --image screenshot.png` |
| 把腳本編譯成 WASM | `rustomation build my_script.rs -o my_script.wasm` |
| 查詢 App 與 Bundle ID | `cua-driver call list_apps` |
| 列出可見視窗 | `cua-driver call list_windows '{"on_screen_only":true}'` |
| 為指定視窗產生 `target()` | `rustomation windows --id 1234 --rust` |
| 查看或停止背景工作 | `rustomation service status`、`rustomation service stop` |

可用 `--json` 取得結構化結果，例如 `rustomation preview my_script.wasm --window 1234 --json`。各指令的完整參數可用 `--help` 查詢。

### 撰寫 Rust 腳本

從[鍵盤範例](templates/script/src/script.rs)開始。用 `plan()` 排列操作。有使用截圖座標時，用 `anchor_text()` 指定定位文字，或用 `anchor_image()` 回傳參考 PNG 的位元組。可加上 `target()` 自動選擇唯一符合條件的視窗。省略時，請用 `--window` 指定實際視窗。

| 操作 | 腳本 API |
| --- | --- |
| 左鍵點擊或雙擊 | `Action::Click(point)`、`Action::DoubleClick(point)` |
| 在指定位置捲動 | `Action::scroll(point, ScrollDirection::Down, 3)` |
| 在同一視窗拖曳 | `Action::drag(start, end)` |
| 設定原生文字欄位、滑桿或步進器 | `Action::set_value("欄位名稱或 AXIdentifier", "新值")` |
| 按鍵與輸入 | `Action::press_key("cmd+a")`、`Action::type_text("文字")` |

背景捲動和拖曳視 App 與控制項而定。Cua 拒絕派送時，腳本會停在該步。設值須找到唯一的原生控制項並讀回確認，預覽只顯示字數。舊版 `input-script` WASM 須用 Rust 原始碼重新編譯。 [Cua macOS 操作支援](https://github.com/trycua/cua/blob/main/libs/cua-driver/docs/action-support.md#native-macos)

在專案根目錄執行以下命令，再開啟文件中的 `script_api` 模組。

```sh
cargo doc --locked --no-deps --open
```

只編譯並執行你信任的腳本。避免將密碼寫進腳本，原始碼與編譯成果可能留在本機快取。

### OCR 與服務更新

- 安裝時可略過 OCR 語言設定。日後可用 `rustomation ocr-languages` 查詢支援語言，或用 `rustomation ocr-setup` 設定辨識語言。
- 更新服務前，請先等工作結束。若服務仍在執行，用 `rustomation service shutdown` 關閉閒置服務。再從專案根目錄執行以下命令，安裝新的執行檔並備份原有服務。

```sh
cargo install --path . --locked --force
rustomation service install --update
```

## 開發與貢獻

本機建置及測試流程見[貢獻指南](CONTRIBUTING.md)。上游追蹤項目見 [TODO](TODO.md)。
