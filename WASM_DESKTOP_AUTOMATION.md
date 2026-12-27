# Dioxus 桌面自動化平台

**使用者寫好一份 `.rs`，由腳本選窗或手動指定視窗，按「背景執行」就能開始操作。** Dioxus Desktop 負責介面，Rust 宿主在需要時呼叫 Cargo 編譯腳本，再用 Wasmtime 執行元件，最後透過內嵌的 Cua Driver 操作指定視窗。更新腳本不用重編桌面 App，通常也不用重新向 macOS 授權。

桌面版已打包為 `Rustomation.app`。[Rust 腳本](script/click_beast_grid.rs) 以 Brave 的 Bundle ID 和「神姬計劃X」標題選窗，沿用舊 Swift 版的量測值。兩張既有截圖都已驗證 6 × 3 格規則。缺少權限時，預覽會停止並提示授權。建置和操作方式見 [README](README.md)，啟動前請確認[背景執行的視窗條件](README.md#一邊工作一邊執行)。

## 使用者故事｜從寫好 Rust 到第一次點擊

> 我在編輯器寫好 `click_beast_grid.rs`，讓腳本找到唯一符合的 Brave 視窗，按「背景執行」。我希望平台自動處理編譯、找出「武器」文字並開始逐格點擊。寫錯時，我想直接看到原始碼行號，修好再按一次，期間不能誤跑上一次的腳本。

| 使用者動作 | 介面回饋 | 對目標視窗的影響 |
| --- | --- | --- |
| 背景執行 | 編譯或重用元件，定位視窗後依選項縮小，Dock 顯示進度 | 通過檢查後等候輸入空檔再送出點擊，無須先按預覽。 |
| 預覽 | 走相同的編譯與定位流程，最後顯示帶編號的截圖 | 可以讀取視窗，點擊次數固定為零。 |
| 停止 | 顯示已停止及已確認的點擊數 | 丟棄晚到的編譯或計算結果，停止派送後續操作。已送出的事件無法撤回。 |

### 循序圖｜誰在什麼時候做事

以下以授權已具備的成功路徑為主。每次按下按鈕都建立新的任務，固定當下的原始碼內容、執行模式和選窗方式。使用者可以繼續編輯，修改從下一次執行才生效。

```mermaid
sequenceDiagram
    actor U as 使用者
    participant UI as Dioxus
    participant H as Rust 宿主
    participant C as Cargo
    participant W as Wasmtime
    participant D as Cua Driver
    participant B as Brave
    U->>UI: 選擇依腳本選窗或指定視窗，按背景執行或預覽
    UI->>H: 程式碼快照、模式、選窗方式與手動選定的視窗（如有）
    H->>H: 建立任務，檢查腳本快取
    alt 首次執行或建置輸入有變
        H-->>UI: 編譯中
        H->>C: 套用腳本範本，建置 wasm32-wasip2
        C-->>H: 本次產生的 .wasm 元件
    else 相同版本已通過驗證
        H->>H: 讀取快取的 .wasm
    end
    H->>W: 驗證 WIT，建立本次實例
    opt 已匯出 target
        H->>W: target()
        W-->>H: 應用程式與視窗標題條件
    end
    alt 依腳本選窗
        H->>D: 列出可用視窗
        D-->>H: 應用程式、PID、視窗 ID、標題與範圍
        H->>H: 查詢 Bundle ID，僅綁定唯一符合的視窗
    else 手動指定視窗
        H->>H: 若有 target()，檢查指定視窗符合條件
    end
    H->>W: anchor-text()
    W-->>H: 武器
    H->>D: 檢查授權並讀取指定視窗
    D-->>H: 無障礙樹與截圖
    H->>H: 找出文字中心，必要時用 Vision
    H->>W: plan(定位點, 寬, 高)
    W-->>H: 18 個有序點位
    H->>H: 檢查座標、目標與取消狀態
    alt 預覽
        H-->>UI: 顯示截圖與編號，結束
    else 背景執行
        H-->>UI: 計畫通過，依使用者選項縮到 Dock
        loop 依序處理各點
            opt 正在打字、捲動、拖曳或使用快捷鍵
                H->>H: 等待輸入空檔，重查定位與取消狀態
            end
            H->>H: 核對權限、視窗與取消狀態
            H->>D: click(指定視窗, 截圖座標, background)
            D->>B: 對目標視窗派送點擊
            D-->>H: 派送方式與結果
            H->>H: 核對前景 App 和點擊效果
            H-->>UI: 更新進度與 Dock 標記
        end
    end
```

**開始操控的分界是 Cua 將第一個輸入事件送往 Brave。** 在此之前，WASM 只產生計畫。舉例來說，若定位點是 `(300, 200)`，第一個點擊在截圖的 `(240, 445)`。Driver 回報已送出後，還要觀察畫面才能確認是否生效。

### 流程圖｜何時重編，何時停止

```mermaid
flowchart TD
    Start(["按執行或預覽"]) --> Bind["固定程式碼、模式與選窗方式"]
    Bind --> Source{"腳本格式？"}
    Source -->|WASM| Load
    Source -->|Rust| Cached{"有相符的 WASM 快取？"}
    Cached -->|有| Load["Wasmtime 載入並檢查介面"]
    Cached -->|無| Build["用 Cargo 編譯腳本"]
    Build --> Built{"成功取得本次元件？"}
    Built -->|否| Error["顯示建置錯誤，不執行舊版"]
    Built -->|是| Load
    Load --> Ready{"元件與 WIT 相容？"}
    Ready -->|否| Halt["停止並顯示原因，零點擊"]
    Ready -->|是| Auto{"依腳本自動選窗？"}
    Auto -->|是| Match{"有規則且唯一符合？"}
    Match -->|否| Halt
    Match -->|是| Access{"視窗符合條件且權限有效？"}
    Auto -->|手動| Access
    Access -->|否| Halt
    Access -->|是| Observe["擷取指定視窗，定位文字並計算點位"]
    Observe --> Valid{"定位與點位有效？"}
    Valid -->|否| Halt
    Valid -->|是| Mode{"本次模式？"}
    Mode -->|預覽| Preview(["顯示編號，零點擊"])
    Mode -->|執行| Compare{"已有預覽且目標或點位改變？"}
    Compare -->|是| Preview
    Compare -->|否| StartRun["開始背景執行，依選項縮小編輯器"]
    StartRun --> Input{"手動輸入中？"}
    Input -->|是| Wait["等待操作空檔，期間可停止"]
    Wait --> CheckAnchor{"定位與截圖尺寸仍相同？"}
    CheckAnchor -->|否| Stop
    CheckAnchor -->|是| Guard
    Input -->|否| Guard{"目標仍有效且未取消？"}
    Guard -->|否| Stop(["停止，不再派送"])
    Guard -->|是| Click["Cua 送出下一個點擊"]
    Click --> Result{"背景派送有效、目標未搶前景且點擊生效？"}
    Result -->|否或結果不明| Stop
    Result -->|是| More{"還有點位？"}
    More -->|有| Input
    More -->|無| Done(["完成"])
```

[macOS 背景執行](src/desktop/background.rs) 在綁定執行目標時，以 `NSProcessInfo` 登記使用者發起的工作，允許系統正常休眠。工作完成、中止或失敗時會釋放登記。宿主透過 Core Graphics 查詢按鈕、修飾鍵狀態與最近輸入時間，沒有安裝鍵盤監聽器。Cua 仍可能在背景派送期間短暫改變焦點。若操作後發現原本在背景的目標 App 成為前景，停止後續點擊。若使用者自行切換到另一個工作 App，宿主不會搶回原本焦點。

背景執行緒一次處理一個任務，收到結束事件前無法開始下一次。停止按鈕直接設定該任務的取消旗標。編譯中可以停止 Cargo，已進行的原生呼叫則需等待返回。每次點擊前會再次檢查取消旗標。若 Cua 回報無法驗證，宿主最多讀取兩次畫面，檢查點擊區域是否變化。動畫也會造成變化，這項判斷仍需在實際應用程式校準。

### 從單一 `.rs` 產生可載入的元件

使用者需提供 `anchor_text()` 和 `plan(...)`，可加上 `target()` 宣告視窗條件。平台維護一份小型 Rust 函式庫範本，提供 `Point`、`Cargo.toml`、`Cargo.lock`、WIT 和 [`wit-bindgen` 匯出程式碼][guest-bindgen]。執行時將編輯器快照放入範本的 `src/script.rs`，再把編譯錯誤的行號映射回使用者的檔案。一般只有 `fn main()` 的程式需要先改成這份介面。

範例直接見 [click_beast_grid.rs](script/click_beast_grid.rs)。編輯器和 WASM 範本共用這份原始碼。檔案從父模組匯入 WIT 產生的 `Point`，宿主負責預覽、停止和檢查視窗。

範本設為 `crate-type = ["cdylib"]`，並在專案目錄內執行下列命令。Rust 的 [`wasm32-wasip2` 目標][rust-component]可直接產生 WebAssembly 元件。桌面 App、Cua 和 Wasmtime 都留在本機端。

```sh
cargo build --locked --lib --target wasm32-wasip2 --message-format=json
```

- **首次建置**需有 Rust、Cargo、`wasm32-wasip2` 標準函式庫及範本依賴。缺少目標時，顯示 `rustup target add wasm32-wasip2` 的安裝提示。若直接載入相容的 `.wasm`，略過 Cargo。
- **建置成功**須同時核對退出狀態及 [Cargo JSON 訊息][cargo-json]。只讀取本次目標套件的 `compiler-artifact` 內的 `.wasm`。失敗時顯示 `compiler-message` 和工具錯誤，不從輸出目錄撿舊檔。
- **重複執行**以原始碼、範本、WIT、鎖定依賴、Rust 工具鏈、目標與建置選項辨識版本。命中快取可跳過 Cargo 建置，仍會讀取工具鏈版本。每次仍建立新的 Store 與實例，重新取得視窗狀態並計算點位，避免沿用過期座標。
- **編譯與執行分開管理。** Cargo 的[建置腳本][cargo-scripts]和[程序巨集][rust-macros]會在宿主上執行。第一版只編譯自有原始碼與信任的範本依賴。Wasmtime 的限制從載入元件才開始適用。

## 架構與分工

桌面程式啟用 Dioxus 的 [`desktop` 功能][dioxus-launch]。[Dioxus Desktop][dioxus] 使用系統 WebView 顯示介面，Rust 程式在本機執行。WASM 是自動化腳本的格式，腳本由 Rust 端的 [Wasmtime][wasmtime] 載入。整個流程不依賴語言模型、Python、Node.js、MCP 或獨立的 Cua 常駐程序。

```mermaid
flowchart TD
    UI["Dioxus Desktop<br/>編輯腳本、選擇視窗、預覽、執行、停止"]
    Host["Rust 宿主<br/>管理任務、驗證計畫、回報進度"]
    Build["Cargo 與 rustc<br/>背景編譯腳本"]
    Wasm["Wasmtime<br/>執行自有 WASM 元件"]
    Driver["Cua 轉接層<br/>cua-driver-sdk"]
    OCR["macOS Vision<br/>辨識視窗截圖中的文字"]
    App["目標視窗，例如 Brave"]
    UI -->|操作指令| Host
    Host -->|預覽與執行結果| UI
    Host -->|需要編譯時提供 .rs| Build
    Build -->|.wasm 或編譯診斷| Host
    Host -->|WIT 傳入定位點及圖片尺寸| Wasm
    Wasm -->|依序回傳點擊位置| Host
    Host -->|擷取視窗與送出點擊| Driver
    Driver --> App
    Driver -->|視窗快照| Host
    Host -->|需要文字定位時傳入截圖| OCR
    OCR -->|文字與位置| Host
```

| 模組 | 職責 | 實作原則 |
| --- | --- | --- |
| Dioxus 介面 | 編輯 Rust、選擇視窗、標示錯誤行號、顯示預覽和執行進度 | 介面送出指令並接收事件。編譯、OCR 和 WASM 計算交給背景工作，避免卡住停止按鈕。 |
| Rust 宿主 | 綁定目標視窗、排程、取消、驗證結果 | 第一版一次跑一個任務。預覽和執行共用同一套定位與驗證邏輯。 |
| WASM 執行環境 | 載入符合 WIT 的元件，執行腳本規則 | 共用 Wasmtime Engine，啟用 `consume_fuel`。每次執行建立獨立 Store，透過 [`set_fuel`][wasmtime-store] 限制運算量。 |
| 桌面操作 | 使用 Cua 取得[視窗快照][cua-state]、無障礙元素與截圖，送出指定視窗的點擊 | 用平台自己的 `DesktopDriver` 介面隔離 SDK 型別，測試時可替換為只記錄操作的實作。 |
| 文字辨識 | 在 macOS 使用 Apple Vision，沿用繁體中文與英文辨識設定 | 從 Cua 取得同一張截圖，輸出左上角為原點的像素座標。更換 OCR 實作時維持相同座標契約。 |

## Rust 如何嵌入 Cua Driver

桌面操作使用 [`cua-driver-sdk`][cua-manifest]。這個 crate 在查核的版本設有 `publish = false`，和管理沙箱的 [`cua-sdk`][cua-sandbox] 用途不同。桌面程式的 [Cargo.toml](Cargo.toml) 已固定 SDK 和契約套件的同一個 Git 提交版本，並保留 `Cargo.lock`。

```toml
[target.'cfg(target_os = "macos")'.dependencies]
cua-driver-contract = { git = "https://github.com/trycua/cua.git", rev = "0ed7da29a625d5231db674ac6f50aa54cd417ef0" }
cua-driver-sdk = { git = "https://github.com/trycua/cua.git", rev = "0ed7da29a625d5231db674ac6f50aa54cd417ef0" }
```

1. **首次列出視窗時**檢查系統授權。通過後使用 [`CuaDriver::create(None)`][cua-create] 在宿主程序內建立 Driver，讓任務共用同一個實例。
2. **執行時**由轉接層呼叫 [`list_windows`、`get_window_state` 和 `click`][cua-methods]。宿主持有程序 ID、視窗 ID 與快照，腳本只處理自己的計算資料。
3. **離開時**停止接收新任務，取消剩餘操作，等待進行中的呼叫結束，再呼叫 [`shutdown().await`][cua-shutdown]。

### 建置前檢查

- 上游在此提交[指定 Rust 1.97.1][cua-toolchain]。目前已在本機用 Rust 1.96.0 成功編譯這個提交版本。升級 Cua 時要重新核對工具鏈、API 和驗收案例。
- 本機的 `/opt/homebrew/bin/dx` 指向 Deno。若使用 Dioxus CLI，先用 `command -v dx` 和 `dx --version` 確認實際執行的是哪一套工具。

## macOS 權限與腳本更新

[權限分析模組](src/permissions.rs) 在編輯時用 `syn` 解析 Rust 頂層函式，不會編譯或執行編輯中的程式。文字、註解、巢狀函式和其他型別的方法不會觸發同名規則。巨集及條件編譯可能讓靜態估算不完整。CLI 對 WASM 只驗證 `click-script` 介面，無須實例化或呼叫 `target()`。Dioxus 開啟 WASM 時先顯示該介面的估算，預覽或執行才驗證元件。

| 情境 | 權限檢查 |
|---|---|
| 本機圖片預覽 | 不操作桌面，不要求權限 |
| 視窗清單、`target()`、`anchor_text()` | 螢幕錄製用於讀取標題與畫面。沒有輔助使用時，預覽略過無障礙樹，改用 Vision 辨識截圖。 |
| 真實執行 `plan()` 點位 | 定位需要螢幕錄製，背景點擊另需輔助使用。每次點擊前重查，撤銷後停止。 |

介面對每項缺少的權限產生設定連結。操作若因缺少權限被拒，權限列優先顯示該操作的實際需求。一般編譯或驅動錯誤不會被當成權限問題。回到 App 時會重查，不自動續跑已停止的操作。

第一版以自己撰寫、信任的腳本為主。**系統權限由桌面 App 管理，平台不另外實作逐支腳本授權。** 在兩個設定頁都以「Rustomation」這一列為準。首次啟用新 Bundle ID 時，請核對 [macOS 權限開關](README.md#在系統設定中開啟哪個開關)。將 `.rs` 原始碼與可重建的 `.wasm` 快取分開存放在 App 套件外。新版本從下一次執行開始生效。

| 情境 | 平台行為 |
| --- | --- |
| 首次使用或使用者撤銷權限 | 透過 [Cua 的 macOS 權限 API][cua-permissions] 檢查「輔助使用」與「螢幕錄製」。在介面列出缺少的項目，使用者要求時才啟動授權流程，返回後重新檢查。 |
| 增加或修改既有介面的腳本 | 宿主載入新元件並檢查 WIT 是否相容。使用相同 App 已取得的能力，通常不會觸發新的系統授權。 |
| 更新或改簽桌面 App | 維持穩定的簽章身分。現有 `WeaponGridClicker.app` 使用 ad hoc 簽章，重編後可能再次出現權限提示，詳見 [Apple 對程式身分的說明][apple-tcc]。 |
| 日後開放第三方腳本 | 另行設計可讀取的視窗與允許的操作。由宿主限制可呼叫的介面，避免把完整 Driver 傳給外掛。 |

## 第一版腳本介面

以 [WIT][wit] 定義一個「文字定位後依序點擊」的腳本。腳本提供要找的文字，例如「武器」。宿主定位後，將該文字的中心點及截圖尺寸交給腳本。腳本回傳有序的點擊位置或錯誤訊息。

```wit
package automation:desktop@0.1.0;

interface planner {
    record point {
        x: f64,
        y: f64,
    }

    anchor-text: func() -> string;
    plan: func(anchor: point, width: u32, height: u32) -> result<list<point>, string>;
}

world click-script {
    export planner;
}
```

宿主以 `wasmtime::component::bindgen!` 產生 Rust 綁定，載入匯出 `planner` 的 WASM 元件。Rust 標準函式庫可能帶入 WASI 介面。宿主連結 [WASI Preview 2][wasi-linker] 時使用[受限的執行環境][wasi-ctx]，不開放本機目錄、外部網路或直接鍵鼠操作。日後若腳本需要根據點擊後的畫面決定下一步，再擴充 WIT 介面。

## 如何選擇視窗

採用**模糊搜尋找候選、產生可讀的 Rust 條件、每次執行唯一比對**。查詢資料只留在宿主。WASM 匯出 `target()`，無法直接取得整份視窗清單。原本的 `click-script` 介面仍有效，新範本另提供 `target-spec` 匯出。實際用法見 [README](README.md#查詢應用程式和視窗)。

| 方式 | 適合 | 限制及取捨 |
|---|---|---|
| App 與視窗清單、JSON | 查識別碼、串接工具 | 項目多時需要搜尋 |
| 內建模糊搜尋或外接 fzf | 第一次尋找目標 | 排名會變，不能拿第一名自動點擊 |
| 選一個視窗後產生 Rust 條件 | 日常撰寫腳本 | 標題若會變動，需留下穩定片段 |
| 手動指定視窗 ID | 多個相似視窗並存 | ID 僅適用這次開啟的視窗 |
| 跟隨前景視窗或游標 | 臨時操作 | 焦點會漂移，本版不採用 |
| 瀏覽器分頁網址 | 同標題、不同網站 | 需要額外的瀏覽器整合，本版不支援 |

Cua 的 `list_apps` 提供名稱和 Bundle ID。`list_windows` 提供每個視窗的 PID，宿主透過 macOS 的 `NSRunningApplication` 查該 PID 的 Bundle ID。腳本若已指定 Bundle ID，執行時查不到就視為不符。自動選窗成功後固定 PID、視窗 ID、標題、應用程式與範圍。每次點擊前檢查這份資料，發現變更就停止。Dioxus 也會比較預覽和執行的目標，CLI 的兩次獨立呼叫則不共用預覽。

## 用 Brave 武器欄驗證設計

### 從定位到點擊

1. **選定視窗。** 預設依腳本的 `com.brave.Browser` 和標題片段「神姬計劃X」選窗，使用者也能在 Dioxus 指定符合條件的 Brave 視窗。宿主記住程序和視窗 ID，擷取該視窗快照。若無法唯一確認目標就停止。
2. **取得定位點。** 腳本的 `anchor-text()` 回傳「武器」。先檢查視窗是否有能穩定定位的無障礙元素。若畫面只公開整塊畫布，就用 Vision 在截圖上找文字。沿用 Swift 規則，取包含「武器」且位置最上方的文字中心。
3. **計算 18 格。** 令定位點為 `(ax, ay)`。第 `r` 列、第 `c` 欄的中心為 `(ax - 60 + 249 × c, ay + 245 + 249 × r)`。列從 0 到 2，欄從 0 到 5，每列由左到右，再往下一列。這些數值只適用於已校準的畫面比例。
4. **驗證計畫。** 確認本案例有 18 個不重複的有限座標，且全部落在截圖內。若選擇預覽，Dioxus 在同一張截圖上標出 1 到 18，然後結束。
5. **執行並允許中止。** 直接執行使用本次新算出的點位。從預覽頁執行時也會重新定位，修改腳本或更換視窗會要求更新預覽。截圖尺寸、定位文字、點位數量改變，或定位點及任一點的任一軸偏差超過 1 像素時，停止並更新預覽。即使點位相同也不保證縮放或內容沒有改變。每次點擊前檢查取消狀態和目標視窗。

**座標只轉換一次。** 舊版 Swift 程式把截圖像素換成螢幕座標後交給 `CGEvent`。Cua 的[指定視窗點擊][cua-click]直接使用該視窗截圖的像素，不再加上螢幕原點。預覽圖縮放只影響畫面上的標記位置。

### 驗收條件

[Rust 到 WASM 的整合測試](src/run/tests.rs) 會檢查選窗條件、預覽零點擊、18 個點位的順序及中止行為。測試中的記錄器只用來驗證派送流程。安裝後的 CLI 分別載入 `.rs` 與 `.wasm`，用 `preview --image` 對兩張本機截圖各算出 18 個點，皆為零點擊。下表也列出待在真實視窗驗證的項目。

| 測試 | 通過條件 |
| --- | --- |
| 腳本計算 | 輸入定位點 `(300, 200)`、尺寸 `2880 × 1800`，應回傳 18 點。第 1、6、7、18 點依序為 `(240, 445)`、`(1485, 445)`、`(240, 694)`、`(1485, 943)`。 |
| 既有截圖 | 用本機的 `img/weapon-latest.png` 和 `img/beast-latest.png` 測試 Vision。對同一定位點，比對腳本與 Swift 的 `inferGrid` 在轉換成螢幕座標前的結果。 |
| 更新腳本 | 在不重編 App 的情況下替換相容元件，下一次預覽應反映新規則。若在預覽後換版，舊預覽失效，不送出點擊。 |
| 錯誤與取消 | 找不到文字、尺寸不相容、點位越界、WIT 不相容或計算超限時，顯示原因並維持零點擊。中途取消或視窗失效時，停止後續操作。 |
| 背景點擊 | 保持另一個 App 在前景，在可還原的測試畫面確認目標格狀態改變，游標與前景皆未改變。若背景操作被拒絕，停止並說明原因，不自動改用前景。 |
| 不確定的操作結果 | 逾時後先重新讀取畫面。無法確認是否已生效時標示「結果未確認」並停止，避免重複點擊。 |

## 選型依據

| 方案 | 優點 | 取捨 |
| --- | --- | --- |
| **Cua Driver，第一版後端** | 能指定視窗、讀取無障礙樹和截圖，也支援部分背景操作。 | 背景輸入有[平台和應用程式限制][cua-platform]。[視覺辨識擴充][cua-vision]需另裝且已凍結功能開發，因此保留 Vision。 |
| Swift 原生實作 | 已有 Vision 與格子計算，可作為遷移基準。 | 既有 `CGEvent` 流程會移動系統游標，僅適用於 macOS。 |
| [Enigo][enigo] | 適合 Rust 程式直接送出鍵鼠事件。 | 截圖、視窗管理和元素定位要另外整合。第一版先維護一個操作後端，避免兩套點擊行為不一致。 |

以下專案提供外掛設計參考。在查閱的公開實作中，四者都未見直接整合 [`trycua/cua`](https://github.com/trycua/cua) 的證據。

| 專案 | 可以借用的做法 | 適用範圍 |
| --- | --- | --- |
| RsClaw | 用 [WIT 定義桌面介面][rs-wit]，由[宿主檢查操作權限][rs-host]。 | [一般點擊][rs-click]使用 Enigo。若擴充成互動式腳本，可參考它的宿主函式設計。 |
| Robost 0.1.2 | 以 [WASI 標準輸入輸出交換 JSON][robost-host]，方便重播輸入。 | [鍵鼠操作][robost-input]與[模板比對][robost-vision]各自獨立。現階段採用 WIT 提供型別檢查。 |
| [Floneum][floneum] | 將隔離的 WASM 外掛組成視覺化流程。 | 日後要讓使用者拖拉編排步驟時再評估。 |
| [Zellij][zellij] | 將讀取狀態、變更狀態和輸入文字分開授權。 | 適合未來的第三方腳本管理，第一版自有腳本不需額外授權介面。 |

[dioxus]: https://dioxuslabs.com/learn/0.7/guides/platforms/desktop/
[dioxus-launch]: https://docs.rs/dioxus/latest/dioxus/fn.launch.html
[wasmtime]: https://docs.wasmtime.dev/api/wasmtime/component/index.html
[wasmtime-store]: https://docs.wasmtime.dev/api/wasmtime/struct.Store.html#method.set_fuel
[wit]: https://component-model.bytecodealliance.org/design/wit.html
[rust-component]: https://component-model.bytecodealliance.org/language-support/building-a-simple-component/rust.html
[guest-bindgen]: https://docs.rs/wit-bindgen/latest/wit_bindgen/macro.generate.html
[cargo-json]: https://doc.rust-lang.org/cargo/reference/external-tools.html
[cargo-scripts]: https://doc.rust-lang.org/cargo/reference/build-scripts.html
[rust-macros]: https://doc.rust-lang.org/reference/procedural-macros.html
[wasi-linker]: https://docs.wasmtime.dev/api/wasmtime_wasi/p2/fn.add_to_linker_sync.html
[wasi-ctx]: https://docs.wasmtime.dev/api/wasmtime_wasi/struct.WasiCtxBuilder.html
[cua-manifest]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/crates/cua-driver-sdk/Cargo.toml#L1-L17
[cua-sandbox]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua/README.md#sandboxes-rust
[cua-create]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/crates/cua-driver-sdk/src/lib.rs#L803-L808
[cua-methods]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/crates/cua-driver-sdk/src/lib.rs#L743-L785
[cua-shutdown]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/crates/cua-driver-sdk/src/lib.rs#L1530-L1545
[cua-permissions]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/crates/cua-driver-sdk/src/lib.rs#L140-L185
[cua-toolchain]: https://github.com/trycua/cua/blob/0ed7da29a625d5231db674ac6f50aa54cd417ef0/libs/cua-driver/rust/rust-toolchain.toml
[apple-tcc]: https://developer.apple.com/forums/thread/678819
[rs-wit]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-plugin/src/wit/world.wit#L278-L330
[rs-host]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-plugin/src/wasm_runtime.rs#L3177-L3252
[rs-click]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-desktop/src/native.rs#L1988-L2001
[robost-host]: https://docs.rs/crate/robost-plugin-host/0.1.2/source/src/lib.rs
[robost-input]: https://docs.rs/crate/robost-input/0.1.2/source/src/lib.rs
[robost-vision]: https://docs.rs/crate/robost-vision/0.1.2/source/src/lib.rs
[enigo]: https://github.com/enigo-rs/enigo
[floneum]: https://floneum.com/
[zellij]: https://zellij.dev/documentation/plugin-api-permissions
[cua-click]: https://cua.ai/docs/cua-driver/reference/mcp-tools/click-and-type
[cua-state]: https://cua.ai/docs/cua-driver/reference/mcp-tools/apps-windows-and-screen
[cua-vision]: https://cua.ai/docs/cua-driver/guides/visual-regions
[cua-platform]: https://cua.ai/docs/cua-driver/concepts/platform-support
