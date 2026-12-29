# Rustomation

用 CLI 編譯、預覽與執行 Rust 自動化腳本，將點擊、按鍵、快捷鍵與文字輸入送往指定的 macOS 視窗。

## 安裝

目前已在 Apple Silicon Mac 上驗證。從原始碼安裝需要透過 rustup 安裝的 Rust 工具鏈，以及 Xcode Command Line Tools（`xcode-select --install`）。以下命令在專案根目錄執行。

編譯 `.rs` 腳本需要 WASM 目標。只使用已編譯的 `.wasm` 元件時可省略這一步。

```sh
rustup target add wasm32-wasip2
```

### 安裝 CLI

```sh
./scripts/install-service.sh
cargo install --path crates/rustomation --locked --bin rustomation
./scripts/trust-client.sh "$(command -v rustomation)"
rustomation --help
```

### macOS 權限

列出或預覽實際視窗需要「螢幕錄製」，執行時還需要「輔助使用」。請先將官方 Cua Driver 安裝到 `/Applications/CuaDriver.app`。用 `rustomation permissions --request` 開啟授權引導，將權限授予 `CuaDriver.app`，再用 `rustomation permissions` 確認狀態。 [Cua Driver 安裝指南](https://cua.ai/docs/cua-driver/quickstart)

`--request` 會在終端機顯示官方授權引導的進度，並等流程結束。Cua Driver 平時在背景執行，可用 `cua-driver permissions status --json` 查看 `daemon_running`。

編譯和使用本機圖片預覽不需要 Cua Driver 或桌面權限。

查權限及操作實際視窗時，Rustomation 會在需要時於背景啟動 Cua Driver 並等候連線。首次使用或權限遭撤銷時，請完成 macOS 授權引導。

## 使用說明

**`rustomation run` 會操作實際視窗。** 請先預覽並核對目標視窗與操作順序。鍵盤輸入會送到目標視窗目前聚焦的欄位，已送出的操作無法撤回。

### 使用 CLI

以下範例使用專案內的鍵盤腳本。先在測試視窗聚焦空白文字欄位，再把 `1234` 換成 `windows` 列出的視窗 ID。

```sh
rustomation windows
rustomation preview crates/rustomation-script/src/script.rs --window 1234
```

核對預覽後，在同一個測試視窗執行。腳本會輸入 `Rustomation`。按 Ctrl+C 可停止後續操作。

```sh
rustomation run crates/rustomation-script/src/script.rs --window 1234
```

CLI 會隱藏 Cua 的自動化游標，並把操作送到指定視窗。執行中可切到目標視窗。若正在使用鍵盤或滑鼠，腳本會等操作暫停後核對同一個視窗再繼續。畫面定位真的改變時會停止。進度中的「已派送」表示 Cua 已送出操作，畫面可以沒有變化。

| 需求 | 命令 |
| --- | --- |
| 用本機截圖預覽 | `rustomation preview my_script.rs --image screenshot.png` |
| 把腳本編譯成 WASM | `rustomation build my_script.rs -o my_script.wasm` |
| 查詢 App 與 Bundle ID | `rustomation apps 關鍵字` |
| 為指定視窗產生 `target()` | `rustomation windows --id 1234 --rust` |
| 查看或停止背景工作 | `rustomation service status`、`rustomation service stop` |

可用 `--json` 取得結構化結果，例如 `rustomation preview my_script.wasm --window 1234 --json`。各指令的完整參數可用 `--help` 查詢。

### 撰寫 Rust 腳本

從[鍵盤範例](crates/rustomation-script/src/script.rs)開始。用 `plan()` 排列操作，包含點擊時須用 `anchor_text()` 指定定位文字。可加上 `target()` 自動選擇唯一符合條件的視窗。省略時，請用 `--window` 指定實際視窗。

在專案根目錄執行以下命令可開啟完整的腳本 API 文件。

```sh
cargo doc -p rustomation-script --locked --no-deps --open
```

只編譯並執行你信任的腳本。避免將密碼寫進腳本，原始碼與編譯成果可能留在本機快取。

### OCR 與服務更新

- 安裝時可略過 OCR 語言設定。日後可用 `rustomation ocr-languages` 查詢支援語言，或用 `rustomation ocr-setup` 設定辨識語言。
- 更新服務前，請先等工作結束。若服務仍在執行，用 `rustomation service shutdown` 關閉閒置服務，再從專案根目錄執行 `./scripts/install-service.sh --update`。

## 開發與貢獻

本機建置及測試流程見[貢獻指南](CONTRIBUTING.md)。
