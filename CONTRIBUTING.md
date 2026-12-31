# 貢獻 wasmation

## 本機開發

請先確認 README 的[安裝需求](README.md#安裝)。以下命令在專案根目錄執行。

```sh
rustup target add wasm32-wasip2
cargo build --locked --bins
```

若要以開發版操作實際視窗，請先安裝服務、登記開發用執行檔，並完成 [macOS 權限設定](README.md#macos-權限)。

```sh
cargo run --locked -- service install
cargo run --locked -- permissions templates/script/src/script.rs --preview
```

## 測試與檢查

```sh
cargo test --locked
cargo clippy --locked --all-targets --features dev-tools -- -D warnings
```

Rustdoc 與 Rust → WASM 整合測試使用同一份 [腳本範例](docs/examples/)。後者透過 Wasmtime 確認元件回傳的選窗條件、定位文字與操作，並以記錄器驗證規劃及派送流程。

`cargo clippy` 檢查宿主和共用的腳本方法。以下指令預設使用 `wasm32-wasip2`，檢查範本在實際腳本目標上的編譯與匯出綁定。

```sh
cargo dev template clippy -- -D warnings
```

也可以用本機截圖驗證腳本預覽。將 `my_script.rs` 和 `screenshot.png` 換成實際檔案路徑。

```sh
cargo run --locked -- preview my_script.rs --image screenshot.png
```

### macOS 實機測試

在專用且已登入的 macOS 測試桌面執行。前景測試視窗需要派送鍵盤事件的權限。測試直接使用 Cua 驗證背景點擊、按鍵、文字輸入及前景焦點，結果適用於當下的 macOS、Driver 與測試 App。

```sh
cargo dev parallel-test --isolated-session
```

## 專案結構

- [`src`](src/) 包含 CLI、macOS 服務、WASM 宿主與 `cargo dev` 開發指令。
- [`templates/script`](templates/script/) 是 CLI 編譯腳本時嵌入的範本，包含腳本 API、範例與 WIT 定義。
- [`tests/fixtures`](tests/fixtures/) 包含 macOS 實機測試使用的視窗程式。

元件分工及本機服務協定見[架構文件](docs/architecture.md)。
