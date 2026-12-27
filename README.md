# Automation

用 Rust 寫點擊規則，在 Dioxus Desktop 裡編輯、預覽和執行。宿主把單一 `.rs` 編譯成 WASM 元件，用 Wasmtime 算出點位，再交給內嵌的 Cua Driver 操作指定視窗。第一版在 Apple Silicon Mac 上開發，預設使用模擬視窗。

## 跑第一個範例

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
2. 在 App 按「授權」，依 macOS 提示允許「輔助使用」與「螢幕錄製」。必要時重開 App。按「重新整理」後，在上方選擇目標視窗。修改腳本沿用宿主的權限。
3. 先用「預覽」核對截圖和點位。範例用「武器」中心左移 60、下移 245 像素作為第一格，間距為 249 像素。這些數值取自原本的畫面比例，改變縮放後需要重新校準。
4. **「執行點擊」會直接操作選定的真實視窗。** 未曾預覽時可直接執行。有預覽後再修改程式或更換目標，需先更新預覽。執行時會重新定位，若點位變動超過 1 像素就停止並顯示新計畫。

只要求背景派送。視窗失效、座標越界或結果不明時會停止，不會自動重試或改用前景點擊。已送出的事件無法撤回。當 Cua 無法提供確定結果，宿主用點擊附近的影像變化作為輔助判斷，動畫也可能造成誤判。**Brave 真實視窗的背景點擊尚待驗證。**

## 腳本與資料

- 只執行自己信任的程式碼。編譯會呼叫本機的 Cargo 和 rustc，原始碼在編譯時可使用 Rust 的檔案讀取巨集。WASM 的執行限制從載入元件才開始生效。
- 宿主只傳入文字中心和截圖尺寸，每次使用新的 Wasmtime Store。每個線性記憶體上限 32 MiB，每次執行有 500 萬單位的 fuel。點位必須落在畫面內，最多 256 個，不可重複。
- 編譯時使用的原始碼副本、建置目錄與成功載入的 WASM 快取位於 `~/Library/Caches/dev.bendwarn.automation/`。本機截圖、建置結果和 App 不納入 Git。

## 開發驗證

以下命令都不會點擊實際視窗。最後一行需要自行提供包含「武器」文字的本機圖片。

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked -- --preview
cargo run --locked -- --demo
cargo run --locked -- --preview /path/to/weapon.png
```

詳細的循序圖、流程圖、權限和技術選型見[架構文件](WASM_DESKTOP_AUTOMATION.md)。Swift 原始碼保留在 Git 的 `330393f`。目前由 [Rust 版 Vision 辨識](src/vision.rs) 取得「武器」的中心，腳本選取目前分頁的 18 格，包含幻獸或飾品分頁。腳本不會按下「確定」。
