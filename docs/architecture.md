# Dioxus 桌面自動化平台

**使用者寫好一份 `.rs`，由腳本選窗或手動指定視窗，按「背景執行」就能開始操作。** Dioxus Desktop 負責介面，Rust 宿主在需要時呼叫 Cargo 編譯腳本，再用 Wasmtime 執行元件，最後透過 Unix socket 把操作計畫交給獨立的 Rustomation Service。服務透過本機 MCP 呼叫持有 macOS 授權的官方 CuaDriver.app。更新腳本可沿用已授權的 Cua Driver。

桌面版位於 `dist/service/Rustomation.app`。工作服務安裝在 `~/Applications/Rustomation Service.app`，Cua Driver 由使用者依[官方流程][cua-install]安裝。缺少權限時，預覽會停止並提示授權。建置和操作方式見 [README](../README.md)，啟動前請確認[桌面版操作說明](../README.md#使用桌面版)。

## 使用者故事｜從寫好 Rust 到第一次點擊

> 我在編輯器寫好表單腳本，讓它找到唯一符合的視窗，按「背景執行」。我希望平台自動編譯、找到「搜尋」標籤並點擊旁邊的輸入欄位。寫錯時，我想直接看到原始碼行號，修好再按一次，期間不能誤跑上一次的腳本。

| 使用者動作 | 介面回饋 | 對目標視窗的影響 |
| --- | --- | --- |
| 背景執行 | 編譯或重用元件，定位視窗後依選項縮小，Dock 顯示進度 | 通過檢查後等候輸入空檔再送出點擊，無須先按預覽。 |
| 預覽 | 走相同的編譯與定位流程，最後顯示帶編號的截圖 | 可以讀取視窗，點擊次數固定為零。 |
| 停止 | 顯示已停止及已派送的步數 | 丟棄晚到的編譯或計算結果，停止派送後續操作。已送出的事件無法撤回。 |

### 循序圖｜誰在什麼時候做事

以下以授權已具備的成功路徑為主。每次按下按鈕都建立新的任務，固定當下的原始碼內容、執行模式和選窗方式。使用者可以繼續編輯，修改從下一次執行才生效。

```mermaid
sequenceDiagram
    actor U as 使用者
    participant UI as Dioxus
    participant H as Rust 宿主
    participant C as Cargo
    participant W as Wasmtime
    participant S as Rustomation Service
    participant D as CuaDriver.app
    participant B as 目標視窗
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
    H->>S: 連線至本機 socket，服務未啟動時由 macOS 開啟
    S->>S: 每次連線核對 UID 和允許的執行檔路徑
    alt 依腳本選窗
        H->>S: 列出可用視窗
        S->>D: 檢查授權，列出視窗
        D-->>S: 視窗資料
        S-->>H: 應用程式、Bundle ID、PID、視窗 ID、標題與範圍
        H->>H: 僅綁定唯一符合的視窗
    else 手動指定視窗
        H->>H: 若有 target()，檢查指定視窗符合條件
    end
    H->>W: anchor-text()
    W-->>H: 搜尋（純鍵盤可無定位文字）
    H->>S: 定位指定視窗與文字
    S->>D: 檢查授權並讀取指定視窗
    D-->>S: 無障礙樹與截圖
    S->>S: 有定位文字才找中心，必要時用 Vision
    S-->>H: 定位點、截圖尺寸、預覽圖（GUI）
    H->>W: actions(定位點, 寬, 高)，由範本呼叫 plan
    W-->>H: 有序操作清單
    H->>H: 驗證每步操作、目標與取消狀態
    alt 預覽
        H-->>UI: 顯示截圖與編號，結束
    else 背景執行
        H-->>UI: 計畫通過，依使用者選項縮到 Dock
        H->>S: 送出綁定視窗、定位文字、尺寸與操作清單
        S->>S: 重新驗證視窗、定位、座標與授權
        loop 依序處理每一步
            opt 正在打字、捲動、拖曳或使用快捷鍵
                S->>S: 等待輸入空檔，重查定位與取消狀態
            end
            S->>S: 核對權限、視窗與取消狀態
            alt 點擊
                S->>D: click(指定視窗, 截圖座標, background)
            else 按鍵或文字
                S->>D: press_key 或 type_text，指定 PID 和視窗 ID
            end
            D->>B: 對目標視窗派送操作
            D-->>S: 派送方式與結果
            S->>S: 核對視窗和背景派送，點擊另查效果
            S-->>H: 用戶端仍連線時回傳進度
            H-->>UI: 更新進度與 Dock 標記
        end
    end
```

**Cua 將第一個輸入事件送往目標視窗時，才開始實際操作。** 在此之前，WASM 只產生計畫。Driver 回報已送出後，還要觀察畫面才能確認是否生效。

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
    Ready -->|是| IPC{"服務可用且允許此用戶端？"}
    IPC -->|否| Halt
    IPC -->|是| Auto{"依腳本自動選窗？"}
    Auto -->|是| Match{"有規則且唯一符合？"}
    Match -->|否| Halt
    Match -->|是| Access{"視窗符合條件且權限有效？"}
    Auto -->|手動| Access
    Access -->|否| Halt
    Access -->|是| Observe["擷取指定視窗，按需定位並計算操作"]
    Observe --> Valid{"定位與操作有效？"}
    Valid -->|否| Halt
    Valid -->|是| Mode{"本次模式？"}
    Mode -->|預覽| Preview(["顯示操作順序，不派送"])
    Mode -->|執行| Compare{"已有預覽且目標或操作改變？"}
    Compare -->|是| Preview
    Compare -->|否| StartRun["開始背景執行，依選項縮小編輯器"]
    StartRun --> Submit{"服務重新驗證整批操作和定位成功？"}
    Submit -->|否| Stop
    Submit -->|是| Input{"手動輸入中？"}
    Input -->|是| Wait["等待操作空檔，期間可停止"]
    Wait --> CheckAnchor{"定位與截圖尺寸仍相同？"}
    CheckAnchor -->|否| Stop
    CheckAnchor -->|是| Guard
    Input -->|否| Guard{"目標仍有效且未取消？"}
    Guard -->|否| Stop(["停止，不再派送"])
    Guard -->|是| Click["Cua 送出下一個點擊、按鍵或文字"]
    Click --> Result{"視窗有效、背景派送成功且通過對應檢查？"}
    Result -->|否或結果不明| Stop
    Result -->|是| More{"還有操作？"}
    More -->|有| Input
    More -->|無| Done(["完成"])
```

[macOS 背景執行](../crates/rustomation/src/desktop/background.rs) 在綁定執行目標時，以 `NSProcessInfo` 登記使用者發起的工作，允許系統正常休眠。工作完成、中止或失敗時會釋放登記。宿主透過 Core Graphics 查詢按鈕、修飾鍵狀態與最近輸入時間，沒有安裝鍵盤監聽器。Cua 仍可能在背景派送期間短暫改變焦點。目標 App 進入前景仍可繼續，只要綁定的視窗有效且服務確認為背景派送。服務不會強制切回原本的 App。

同一時間服務僅接受一個桌面操作，其他用戶端仍能查詢狀態和停止工作。按下停止會設定用戶端取消旗標，若已提交則透過 socket 通知服務。服務在目標檢查完成後、寫入 Cua MCP 前再次檢查旗標。已送出的操作可能仍在進行。編譯可停止 Cargo，Vision 則在獨立程序辨識；取消執行或辨識超過 12 秒時會結束並回收該程序。若 Cua 回報無法驗證點擊效果，宿主最多讀取兩次畫面，檢查點擊區域是否變化。動畫也會造成變化，這項判斷仍需在實際應用程式校準。

### 從單一 `.rs` 產生可載入的元件

使用者需提供 `plan(...)`，計畫含點擊時還需要 `anchor_text()`，可加上 `target()` 宣告視窗條件。平台維護一份小型 Rust 函式庫範本，提供 `Action`、`Point`、`WindowSelector`、`Cargo.toml`、`Cargo.lock`、WIT 和 [`wit-bindgen` 匯出程式碼][guest-bindgen]。執行時將編輯器快照放入範本的 `src/script.rs`，再把編譯錯誤的行號映射回使用者的檔案。一般只有 `fn main()` 的程式需要先改成這份介面。

編輯器的[內建鍵盤範例](../crates/rustomation-script/src/script.rs)可在測試視窗輸入文字。宿主從同一個 crate 取得範本的 Rust API 與 WIT，另外帶入獨立的 `template/Cargo.lock`，讓快取中的腳本可用 `--locked` 編譯。

宿主在快取的腳本專案目錄執行下列命令，從 `cdylib` 產物取得元件。Rust 的 [`wasm32-wasip2` 目標][rust-component]可直接產生 WebAssembly 元件。桌面 App、Cua 和 Wasmtime 都留在本機端。

```sh
cargo build --locked --lib --target wasm32-wasip2 --message-format=json
```

- **首次建置**需有 Rust、Cargo、`wasm32-wasip2` 標準函式庫及範本依賴。缺少目標時，顯示 `rustup target add wasm32-wasip2` 的安裝提示。若直接載入相容的 `.wasm`，略過 Cargo。
- **建置成功**須同時核對退出狀態及 [Cargo JSON 訊息][cargo-json]。只讀取本次目標套件的 `compiler-artifact` 內的 `.wasm`。失敗時顯示 `compiler-message` 和工具錯誤，不從輸出目錄撿舊檔。
- **重複執行**以原始碼、範本、WIT、鎖定依賴、Rust 工具鏈、目標與建置選項辨識 WASM 版本。命中 `components/` 可跳過 Cargo 建置。Wasmtime 再透過 `wasmtime/` 重用編譯結果，GUI 的背景執行緒會在記憶體保留最近一次連結好的 `InstancePre`。每次都用新的 Store 與實例取得視窗狀態並規劃操作。
- **編譯與執行分開管理。** Cargo 的[建置腳本][cargo-scripts]和[程序巨集][rust-macros]會在宿主上執行。第一版只編譯自有原始碼與信任的範本依賴。Wasmtime 的限制從載入元件才開始適用。

## 架構與分工

桌面程式啟用 Dioxus 的 [`desktop` 功能][dioxus-launch]。[Dioxus Desktop][dioxus] 使用系統 WebView 顯示介面，Rust 程式在本機執行。WASM 是自動化腳本的格式，腳本由 Rust 端的 [Wasmtime][wasmtime] 載入。Rustomation Service 管理計畫與工作，並透過本機 stdio MCP 把桌面操作交給 CuaDriver.app。

```mermaid
flowchart TD
    UI["Dioxus Desktop<br/>編輯腳本、選擇視窗、預覽、執行、停止"]
    Host["Rust 宿主<br/>管理任務、驗證計畫、回報進度"]
    Build["Cargo 與 rustc<br/>背景編譯腳本"]
    Wasm["Wasmtime<br/>執行自有 WASM 元件"]
    Service["Rustomation Service<br/>目標驗證與工作生命週期"]
    Driver["CuaDriver.app<br/>macOS 權限、截圖與輸入"]
    OCR["macOS Vision<br/>辨識視窗截圖中的文字"]
    App["目標視窗，例如 Brave"]
    CLI["rustomation CLI"] --> Host
    UI -->|操作指令| Host
    Host -->|預覽與執行結果| UI
    Host -->|需要編譯時提供 .rs| Build
    Build -->|.wasm 或編譯診斷| Host
    Host -->|WIT 傳入定位點及圖片尺寸| Wasm
    Wasm -->|依序回傳點擊、按鍵與文字| Host
    Host <-->|本機 Unix socket| Service
    Service -->|本機 stdio MCP| Driver
    Driver --> App
    Driver -->|視窗快照| Service
    Service -->|需要文字定位時傳入截圖| OCR
    OCR -->|文字與位置| Service
```

| 模組 | 職責 | 實作原則 |
| --- | --- | --- |
| Dioxus 介面 | 編輯 Rust、選擇視窗、標示錯誤行號、顯示預覽和執行進度 | 介面送出指令並接收事件。編譯、OCR 和 WASM 計算交給背景工作，避免卡住停止按鈕。 |
| Rust 宿主 | 綁定目標視窗、排程、取消、驗證結果 | 第一版一次跑一個任務。預覽和執行共用同一套定位與驗證邏輯。 |
| WASM 執行環境 | 載入符合 WIT 的元件，執行腳本規則 | 共用 Wasmtime Engine，啟用 `consume_fuel`。每次執行建立獨立 Store，透過 [`set_fuel`][wasmtime-store] 限制運算量。 |
| 桌面操作 | 使用 Cua 取得[視窗快照][cua-state]、無障礙元素與截圖，將點擊、按鍵和文字送往指定視窗 | 用平台自己的 `DesktopDriver` 介面隔離 Cua 傳輸，測試時可替換為只記錄操作的實作。 |
| 文字辨識 | 在 macOS 使用 Apple Vision，沿用繁體中文與英文辨識設定 | 從 Cua 取得同一張截圖，輸出左上角為原點的像素座標。更換 OCR 實作時維持相同座標契約。 |

## 本機服務協定

用戶端由 [client.rs](../crates/rustomation/src/client.rs) 建立連線，服務端由 [server.rs](../crates/rustomation/src/server.rs) 接收。[ipc.rs](../crates/rustomation/src/ipc.rs) 定義 v1 的請求和回覆。服務以同一位使用者的身分執行，socket 位於 `~/.rustomation/desktop-v1.sock`。目錄模式為 `0700`，socket 模式為 `0600`。啟動時先取得鎖，避免第二個服務移除使用中的 socket。

macOS 提供對端的使用者和程序身分。服務只接受執行檔路徑在 `~/.rustomation/clients` 的同帳戶程式。CLI 與 GUI 也核對服務路徑。本機版以路徑識別用戶端，未做簽章驗證。能修改允許清單或替換其中執行檔的同帳戶程式仍可能取得相同能力。對於不受信任的第三方程式，請勿登記為用戶端。

每個連線接受一個請求。JSON 採 UTF-8 編碼，前置 4 位元組大端序無號長度，長度不包含標頭。請求上限 128 KiB，單一回覆上限 48 MiB。查詢狀態的 JSON 內容為 `{"op":"status"}`。

| op | 行為 |
| --- | --- |
| `status`、`stop`、`shutdown` | 讀進度、停止目前工作、關閉閒置服務。服務不排隊執行新工作。 |
| `permissions` | 傳入布林值 `request`。一般查詢讀取 Cua 回報，`true` 另開啟 Cua 官方授權引導。 |
| `apps`、`windows` | 取得可用的應用程式或可見視窗。 |
| `locate` | 提供 `window`、`label`、`mode` 與 `image`。回傳像素寬高、定位點和選用的預覽圖。 |
| `run` | 提交 `plan` 與 `detach`。服務重新定位並驗證整批操作，再串流回傳 `message`、`clicked` 或 `key_sent`（已派送步數） 與最後的 `done` 或錯誤。 |

`plan.actions` 依順序傳送 `{"Click":{"x":12,"y":20}}`、`{"PressKey":"cmd+a"}` 或 `{"TypeText":"Rust"}`。舊用戶端的 `plan.points` 仍能解讀成點擊。鍵盤文字會透過本機 socket 傳送，CLI 的預覽結果會省略文字內容。

用戶端只傳操作計畫，服務不接受原始碼、WASM 或 Shell 命令。服務持有本次操作的取消旗標。CLI 連線斷開時取消，GUI 送出完整計畫後可離線。要在原連線停止工作，可寫入一個位元組 `0x01`。也可用另一個連線傳送 `stop`。回覆中斷時先查詢狀態，避免重複派送。服務退出不會將任務存入磁碟或自動重播。

## Rustomation 如何連到 CuaDriver.app

工作服務從 `/Applications/CuaDriver.app` 啟動 [`cua-driver mcp --legacy-mcp`][cua-mcp]，用 stdio 連到官方 daemon。[轉接層](../crates/rustomation/src/desktop/mcp.rs) 在初始化時檢查 MCP 協定與各工具的必要參數。[Cargo.toml](../crates/rustomation/Cargo.toml) 裡的 `cua-driver-contract` 用於解析資料與保留 IPC 格式。已驗證的執行版本為 Cua Driver 0.87.0。

1. **列窗前**透過 `check_permissions` 確認權限歸於官方 App，再呼叫 `list_windows`。權限面板可獨立查詢 `cua-driver permissions status --json`。
2. **執行時**使用同一條 MCP 連線維持 session。`get_window_state` 要求原始像素尺寸的 PNG。宿主核對程序 ID 和視窗 ID，再由 Cua 逐步派送背景點擊、按鍵和文字。
3. **連線失敗時**工作停止在最近一個已確認的步驟。再次執行會重新連線與擷取視窗，已送出的步驟留待使用者確認。
4. **關閉服務時**先確認沒有進行中的桌面操作，再關閉服務持有的 MCP 連線。Cua daemon 有自己的生命週期。

## macOS 權限與腳本更新

[權限分析模組](../crates/rustomation/src/permissions.rs) 在編輯時用 `syn` 解析 Rust 頂層函式，不會編譯或執行編輯中的程式。文字、註解、巢狀函式和其他型別的方法不會觸發同名規則。巨集及條件編譯可能讓靜態估算不完整。CLI 對 WASM 檢查 `input-script` 或舊版 `click-script` 介面，無須實例化或呼叫 `target()`。Dioxus 開啟 WASM 時先顯示該介面的估算，預覽或執行才驗證元件。

| 情境 | 權限檢查 |
|---|---|
| 本機圖片預覽 | 不操作桌面，不要求權限 |
| 視窗清單、`target()`、`anchor_text()` | 螢幕錄製用於讀取標題與畫面。沒有輔助使用時，預覽略過無障礙樹，改用 Vision 辨識截圖。 |
| 真實執行 `plan()` | 讀取視窗需要螢幕錄製，點擊、按鍵和文字另需輔助使用。每步前重查，撤銷後停止。 |

介面對每項缺少的權限產生設定連結。操作若因缺少權限被拒，權限列優先顯示該操作的實際需求。首次啟動 CuaDriver.app 時，官方引導會先要求兩項權限並驗證擷取。回到 Rustomation 時會重查，之後由使用者重新發起操作。

第一版以自己撰寫、信任的腳本為主。**系統權限授予 CuaDriver.app。** 在兩個設定頁都以 Cua Driver 這一列為準，見 [macOS 權限設定](../README.md#macos-權限)。將 `.rs` 原始碼與可重建的 `.wasm` 快取分開存放在 App 套件外。新版本從下一次執行開始生效。

| 情境 | 平台行為 |
| --- | --- |
| 首次使用或使用者撤銷權限 | 透過 [Cua 的權限介面][cua-permissions] 檢查「輔助使用」與「螢幕錄製」。使用者可開啟授權引導，返回後重新檢查。 |
| 增加或修改既有介面的腳本 | 宿主載入新元件並檢查 WIT 是否相容，操作沿用 Cua App 的授權。 |
| 更新 GUI、CLI 或服務 | GUI 和 CLI 沿用已登記路徑。工作服務與官方 Cua Driver 各自更新。 |
| 日後開放第三方腳本 | 另行設計可讀取的視窗與允許的操作。由宿主限制可呼叫的介面，避免把完整 Driver 傳給外掛。 |

## Rust 腳本介面

[腳本範本](../crates/rustomation-script/src/lib.rs) 定義 Rust API。在專案根目錄執行 `cargo doc -p rustomation-script --locked --no-deps --open` 可閱讀 rustdoc。[WIT 定義](../crates/rustomation-script/wit/desktop.wit) 將新舊元件分成兩種介面。

| WIT world | 元件匯出與宿主行為 |
| --- | --- |
| `input-script` | `anchor-text` 回傳選填文字，`actions` 回傳依序執行的 `click`、`press-key` 或 `type-text`。未提供定位文字時略過 OCR，原點傳入 `plan`，禁止點擊。 |
| `click-script` | 舊元件匯出 `planner`。宿主將 `plan` 回傳的座標逐一轉為點擊，保留原順序。 |

Rust 腳本只需提供 `plan`，回傳 `Result<Vec<Action>, String>` 或舊有的 `Result<Vec<Point>, String>`。範本另支援 `target()`。每批至多 256 步，輸入文字合計至多 16 KiB。用戶端和服務都在派送前檢查整批計畫。預覽比對涵蓋操作順序、按鍵名稱及完整文字。

鍵盤操作送往指定視窗，實際接收輸入的欄位由 App 焦點決定。服務要求 Cua 回報背景派送，未能確認路徑或派送遭拒就停止，不會重送。按鍵可能沒有畫面變化，效果無從得知時只計為已派送，不保證 App 已接受輸入。

宿主以 `wasmtime::component::bindgen!` 產生 Rust 綁定。Rust 標準函式庫可能帶入 WASI 介面。宿主連結 [WASI Preview 2][wasi-linker] 時使用[受限的執行環境][wasi-ctx]，不開放本機目錄、外部網路或直接鍵鼠操作。日後若腳本需要根據點擊後的畫面決定下一步，再擴充 WIT 介面。

## 如何選擇視窗

採用**模糊搜尋找候選、產生可讀的 Rust 條件、每次執行唯一比對**。查詢資料只留在宿主。WASM 匯出 `target()`，無法直接取得整份視窗清單。原本的 `click-script` 介面仍有效，新範本另提供 `target-spec` 匯出。實際用法見 [CLI 使用說明](../README.md#使用-cli)。

| 方式 | 適合 | 限制及取捨 |
|---|---|---|
| App 與視窗清單、JSON | 查識別碼、串接工具 | 項目多時需要搜尋 |
| 內建模糊搜尋或外接 fzf | 第一次尋找目標 | 排名會變，不能拿第一名自動點擊 |
| 選一個視窗後產生 Rust 條件 | 日常撰寫腳本 | 標題若會變動，需留下穩定片段 |
| 手動指定視窗 ID | 多個相似視窗並存 | ID 僅適用這次開啟的視窗 |
| 跟隨前景視窗或游標 | 臨時操作 | 焦點會漂移，本版不採用 |
| 瀏覽器分頁網址 | 同標題、不同網站 | 需要額外的瀏覽器整合，本版不支援 |

Cua 的 `list_apps` 提供名稱和 Bundle ID。`list_windows` 提供每個視窗的 PID，宿主透過 macOS 的 `NSRunningApplication` 查該 PID 的 Bundle ID。腳本若已指定 Bundle ID，執行時查不到就視為不符。自動選窗成功後固定 PID、視窗 ID、標題、應用程式與範圍。每次點擊前檢查這份資料，發現變更就停止。Dioxus 也會比較預覽和執行的目標，CLI 的兩次獨立呼叫則不共用預覽。

## 驗證腳本

[Rust 到 WASM 的整合測試](../crates/rustomation/src/run/tests.rs) 使用測試視窗與記錄器，檢查選窗、點位、鍵盤操作順序、預覽不派送，以及取消。實際視窗的文字辨識和點位可先用本機截圖透過 `preview --image` 檢查。座標以截圖左上角為原點，Cua 點擊時直接使用該截圖的像素座標。

雙視窗測試直接呼叫 Cua 轉接層，獨立驗證派送方式是否能在前景持續輸入期間保留焦點，並把輸入送往各自的視窗。測試結果適用於該驅動版本、操作和被測 App。正式執行目前仍使用輸入空檔機制。

預覽後若更換腳本、視窗身分、截圖尺寸、定位文字或操作順序，須核對新計畫。定位點與點擊座標的單軸偏差超過 1 像素時也會停止。執行中每步檢查取消狀態和目標視窗。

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
[cua-install]: https://cua.ai/docs/cua-driver/quickstart
[cua-mcp]: https://cua.ai/docs/cua-driver/reference/mcp-tools
[cua-permissions]: https://cua.ai/docs/cua-driver/reference/cli/serve-and-configure#cua-driver-permissions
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
