# 貢獻 Rustomation

## 本機開發

請先確認 README 的[安裝需求](README.md#安裝)。以下命令在專案根目錄執行。

```sh
rustup target add wasm32-wasip2
cargo build --locked -p rustomation --bin rustomation
```

若要以開發版操作實際視窗，請先安裝服務、登記開發用執行檔，並完成 [macOS 權限設定](README.md#macos-權限)。

```sh
./scripts/install-service.sh
./scripts/trust-client.sh "$(pwd)/target/debug/rustomation"
cargo run --locked -p rustomation -- gui
```

## 測試與檢查

```sh
cargo test --locked --workspace
cargo test --locked -p rustomation --no-default-features
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p rustomation --no-default-features --all-targets -- -D warnings
cargo clippy --locked -p rustomation-script --target wasm32-wasip2 -- -D warnings
```

也可以用本機截圖驗證腳本預覽。將 `my_script.rs` 和 `screenshot.png` 換成實際檔案路徑。

```sh
cargo run --locked -p rustomation -- preview my_script.rs --image screenshot.png
```

## 專案結構

- [`crates/rustomation`](crates/rustomation/) 包含桌面版、CLI、macOS 服務與 WASM 宿主。
- [`crates/rustomation-script`](crates/rustomation-script/) 包含腳本 API、範本與 WIT 定義。
- [`scripts`](scripts/) 包含 macOS 打包與安裝指令。

元件分工及本機服務協定見[架構文件](docs/architecture.md)。
