# Rustomation CLI 架構

`rustomation` CLI 讀取 `.rs` 或 `.wasm` 腳本，必要時呼叫 Cargo 編譯，再用 Wasmtime 執行腳本。CLI 根據腳本的條件或 `--window` 選定視窗，並產生操作計畫。`rustomation run` 透過 Unix socket 把計畫提交給本機背景服務（Rustomation Service）。背景服務透過本機 MCP 呼叫持有 macOS 授權的 CuaDriver.app。

`rustomation service install` 將 Cargo 建置的服務組裝、簽署並安裝到 `~/Applications/Rustomation Service.app`，同時登記目前的 CLI 路徑。Cua Driver 由使用者依[官方流程][cua-install]安裝。缺少權限時，預覽會停止並提示授權。建置和操作方式見 [README](../README.md#安裝)。

## 使用者故事｜從寫好 Rust 到第一次點擊

> 我用 `rustomation preview` 檢查表單腳本。CLI 找到唯一符合的視窗，列出以「搜尋」標籤定位後的操作順序。若編譯失敗，我會依錯誤行號修正原始碼，再執行一次預覽。

| 使用者動作 | 介面回饋 | 對目標視窗的影響 |
| --- | --- | --- |
| `run` | 編譯或重用元件，定位視窗並回報派送進度 | 通過檢查後等候輸入空檔再送出操作。 |
| `preview` | 編譯與定位後列出有序操作 | 可以讀取視窗，派送步數固定為零。 |
| Ctrl+C 或 `service stop` | 回報工作停止狀態 | 停止派送後續操作。已送出的事件無法撤回。 |

### 循序圖｜誰在什麼時候做事

以下顯示權限已具備時的實際視窗流程。每次呼叫都建立新的任務，固定已載入的腳本、執行模式和選窗方式。

```mermaid
sequenceDiagram
    actor U as 使用者
    participant H as rustomation CLI
    participant C as Cargo
    participant W as Wasmtime
    participant S as 本機背景服務
    participant D as CuaDriver.app
    participant B as 目標視窗
    U->>H: 執行 preview 或 run，可加 --window 指定視窗
    H->>H: 建立任務，檢查腳本快取
    alt 首次執行或建置輸入有變
        H-->>U: 回報編譯中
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
    H->>S: 列出可用視窗
    S->>D: 檢查授權，列出視窗
    D-->>S: 視窗資料
    S-->>H: 應用程式、Bundle ID、PID、視窗 ID、標題與範圍
    alt 依腳本選窗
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
    S-->>H: 定位點與截圖尺寸
    H->>W: actions(定位點, 寬, 高)，由範本呼叫 plan
    W-->>H: 有序操作清單
    H->>H: 驗證每步操作、目標與取消狀態
    alt 預覽
        H-->>U: 輸出有序操作，結束
    else 背景執行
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
            S->>S: 核對背景派送結果
            S-->>H: 回傳進度
            H-->>U: 回報已派送步數
        end
    end
```

**Cua 將第一個輸入事件送往目標視窗時，才開始實際操作。** 在此之前，WASM 只產生計畫。Driver 回報已送出後，還要觀察畫面才能確認是否生效。

### 流程圖｜何時重編，何時停止

```mermaid
flowchart TD
    Start(["執行 run 或 preview"]) --> Bind["固定程式碼、模式與選窗方式"]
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
    Mode -->|執行| Submit{"服務重新驗證整批操作和定位成功？"}
    Submit -->|否| Stop
    Submit -->|是| Input{"手動輸入中？"}
    Input -->|是| Wait["等待操作空檔，期間可停止"]
    Wait --> CheckAnchor{"定位仍可確認且截圖尺寸相同？"}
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

[macOS 背景執行](../src/desktop/background.rs) 在綁定執行目標時，以 `NSProcessInfo` 登記使用者發起的工作，允許系統正常休眠。工作完成、中止或失敗時會釋放登記。背景服務透過 Core Graphics 查詢按鈕、修飾鍵狀態與最近輸入時間，並以 CLI 專用的 Cua session 隱藏自動化游標。Cua 仍可能在背景派送期間短暫改變焦點。切到同一個目標視窗時，服務會等候鍵鼠操作暫停，重新核對目標和定位再繼續。

如果 Cua 的背景點擊將鍵盤焦點移到同一 App 的另一個視窗，服務會在該步派送後嘗試恢復原本最前面的視窗。恢復前會核對前景 App、視窗順序和最近的鍵鼠操作。

同一時間服務僅接受一個桌面操作，其他用戶端仍能查詢狀態和停止工作。CLI 若因 Ctrl+C 結束，服務會在收到連線斷開後取消工作。服務在目標檢查完成後、寫入 Cua MCP 前再次檢查取消旗標。已送出的操作可能仍在進行。Vision 在獨立程序辨識，取消執行或辨識超過 12 秒時會結束並回收該程序。Cua 確認透過背景路徑送出的點擊會計入已派送進度。即使畫面沒有變化，服務也會繼續處理下一步。

### 從單一 `.rs` 產生可載入的元件

使用者需提供 `plan(...)`，計畫含點擊時還需要 `anchor_text()` 或 `anchor_image()`，可加上 `target()` 宣告視窗條件。平台維護一份小型 Rust 函式庫範本，提供 `Action`、`Point`、`WindowSelector`、`Cargo.toml`、`Cargo.lock`、WIT 和 [`wit-bindgen` 匯出程式碼][guest-bindgen]。執行時將已載入的原始碼放入範本的 `src/script.rs`，再把編譯錯誤的行號映射回使用者的檔案。一般只有 `fn main()` 的程式需要先改成這份介面。

[內建鍵盤範例](../templates/script/src/script.rs)可在測試視窗輸入文字。根目錄的 Cargo 套件提供 CLI 和背景服務，並嵌入 [`templates/script`](../templates/script/) 的 Rust API、WIT 與獨立的鎖定檔，讓快取中的腳本可用 `--locked` 編譯。

CLI 在快取的腳本專案目錄執行下列命令，從 `cdylib` 產物取得元件。Rust 的 [`wasm32-wasip2` 目標][rust-component]可直接產生 WebAssembly 元件。

```sh
cargo build --locked --lib --target wasm32-wasip2 --message-format=json
```

- **首次建置**需有 Rust、Cargo、`wasm32-wasip2` 標準函式庫及範本依賴。缺少目標時，顯示 `rustup target add wasm32-wasip2` 的安裝提示。若直接載入相容的 `.wasm`，略過 Cargo。
- **建置成功**須同時核對退出狀態及 [Cargo JSON 訊息][cargo-json]。只讀取本次目標套件的 `compiler-artifact` 內的 `.wasm`。失敗時顯示 `compiler-message` 和工具錯誤，不從輸出目錄撿舊檔。
- **重複執行**以原始碼、範本、WIT、鎖定依賴、Rust 工具鏈、目標與建置選項辨識 WASM 版本。命中 `components/` 可跳過 Cargo 建置。Wasmtime 透過 `wasmtime/` 重用編譯結果，每次都用新的 Store 與實例規劃操作。
- **編譯與執行分開管理。** Cargo 的[建置腳本][cargo-scripts]和[程序巨集][rust-macros]在本機建置環境執行。第一版只編譯自有原始碼與信任的範本依賴。Wasmtime 的限制從載入元件才開始適用。

## 架構與分工

CLI 在自己的程序內使用 [Wasmtime][wasmtime] 執行腳本。背景服務管理已提交的工作，透過本機 stdio MCP 把桌面操作交給 CuaDriver.app。

```mermaid
flowchart TD
    subgraph CLIProcess["rustomation CLI 程序"]
        CLI["選窗、規劃操作、回報進度"]
        Wasm["WASM 執行環境<br/>Wasmtime"]
        CLI -->|透過 WIT 傳入定位點及圖片尺寸| Wasm
        Wasm -->|回傳有序的操作計畫| CLI
    end
    Build["Cargo 與 rustc<br/>背景編譯腳本"]
    Service["本機背景服務<br/>Rustomation Service"]
    Driver["CuaDriver.app<br/>macOS 權限、截圖與輸入"]
    OCR["macOS Vision<br/>辨識視窗截圖中的文字"]
    App["目標視窗，例如 Brave"]
    CLI -->|需要編譯時提供 .rs| Build
    Build -->|.wasm 或編譯診斷| CLI
    CLI <-->|本機 Unix socket| Service
    Service -->|本機 stdio MCP| Driver
    Driver --> App
    Driver -->|視窗快照| Service
    CLI -->|本機截圖預覽需要文字定位時| OCR
    OCR -->|文字與位置| CLI
    Service -->|需要文字定位時傳入截圖| OCR
    OCR -->|文字與位置| Service
```

| 模組 | 職責 | 實作原則 |
| --- | --- | --- |
| CLI | 讀取腳本、選擇視窗、驗證計畫、輸出預覽與進度 | 可用 `--json` 取得結構化輸出。 |
| WASM 執行環境（Wasmtime） | 載入符合 WIT 的元件，執行腳本函式 | 共用 Wasmtime Engine，啟用 `consume_fuel`。每次執行建立獨立 Store，透過 [`set_fuel`][wasmtime-store] 限制運算量。 |
| 本機背景服務（Rustomation Service） | 讀取指定視窗、定位、重新驗證計畫，並交由 Cua 派送 | 一次執行一個桌面工作，處理等待、取消與派送進度。 |
| 桌面操作 | 使用 Cua 取得[視窗快照][cua-state]、無障礙元素與截圖，將點擊、按鍵和文字送往指定視窗 | 用平台自己的 `DesktopDriver` 介面隔離 Cua 傳輸，測試時可替換為只記錄操作的實作。 |
| 文字辨識 | 在 macOS 使用 Apple Vision，沿用繁體中文與英文辨識設定 | 辨識 Cua 擷取的視窗截圖或本機預覽圖片，輸出左上角為原點的像素座標。 |

## 本機服務協定

用戶端由 [client.rs](../src/client.rs) 建立連線，服務端由 [server.rs](../src/server.rs) 接收。[ipc.rs](../src/ipc.rs) 定義 v1 的請求和回覆。服務以同一位使用者的身分執行，socket 位於 `~/.rustomation/desktop-v1.sock`。目錄模式為 `0700`，socket 模式為 `0600`。啟動時先取得鎖，避免第二個服務移除使用中的 socket。

macOS 提供對端的使用者和程序身分。服務只接受執行檔路徑在 `~/.rustomation/clients` 的同帳戶程式。CLI 也核對服務的執行檔路徑。本機版以路徑識別用戶端，未做簽章驗證。能修改允許清單或替換其中執行檔的同帳戶程式仍可能取得相同能力。對於不受信任的第三方程式，請勿登記為用戶端。

每個連線接受一個請求。JSON 採 UTF-8 編碼，前置 4 位元組大端序無號長度，長度不包含標頭。請求上限 256 KiB，單一回覆上限 48 MiB。查詢狀態的 JSON 內容為 `{"op":"status"}`。

| op | 行為 |
| --- | --- |
| `status`、`stop`、`shutdown` | 讀進度、停止目前工作、關閉閒置服務。服務不排隊執行新工作。 |
| `permissions` | 傳入布林值 `request`。一般查詢會在服務閒置時連線 Cua，桌面工作進行中則直接讀取權限狀態。`true` 開啟 Cua 官方授權引導。 |
| `apps`、`windows` | 取得可用的應用程式或可見視窗。 |
| `locate` | 提供 `window`、`label`、`mode` 與 `image`。回傳像素寬高、定位點和選用的預覽圖。 |
| `locate_image` | 以 Base64 編碼的參考 PNG `reference` 取代文字標籤，回傳相同的定位結果。 |
| `run` | 提交 `plan` 與 `detach`。服務重新定位並驗證整批操作，再串流回傳 `message`、`clicked`、`key_sent` 或 `action_sent`（已派送步數）與最後的 `done` 或錯誤。 |
| `run_image` | 提交含 `plan.anchor_image` 的圖像計畫。服務用同一張參考 PNG 重新定位，再依相同流程派送。 |

`plan.actions` 依順序傳送 `Click`、`DoubleClick`、`Scroll`、`Drag`、`PressKey`、`TypeText` 或 `SetValue`。舊用戶端的 `plan.points` 仍能解讀成點擊。輸入文字和欄位值會透過本機 socket 傳送，CLI 預覽只顯示字數。

用戶端只傳操作計畫，服務不接受原始碼、WASM 或 Shell 命令。服務持有本次操作的取消旗標。CLI 提交 `detach: false`，連線斷開時取消。v1 仍接受用戶端以 `detach: true` 要求工作在斷線後繼續。要在原連線停止工作，可寫入一個位元組 `0x01`，也可用另一個連線傳送 `stop`。回覆中斷時先查詢狀態，避免重複派送。服務退出不會將任務存入磁碟或自動重播。

## Rustomation 如何連到 CuaDriver.app

工作服務從 `/Applications/CuaDriver.app` 啟動 [`cua-driver mcp --legacy-mcp`][cua-mcp]，用 stdio 連到官方 daemon。[轉接層](../src/desktop/mcp.rs) 在初始化時檢查 MCP 協定與各工具的必要參數。[Cargo.toml](../Cargo.toml) 裡的 `cua-driver-contract` 用於解析資料與保留 IPC 格式。已驗證的執行版本為 Cua Driver 0.87.0。

1. **查權限、列窗、定位與執行時**共用服務的 Cua 連線流程。服務透過 `check_permissions` 確認權限歸於官方 App。若已有桌面工作，權限查詢可獨立讀取 `cua-driver permissions status --json`。
2. **執行時**使用同一條 MCP 連線維持 session。`get_window_state` 要求原始像素尺寸的 PNG。背景服務核對程序 ID 和視窗 ID，再由 Cua 逐步派送背景操作。座標操作限定在綁定的視窗。`SetValue` 另讀取同一視窗的無障礙樹，以唯一的名稱或 AXIdentifier 取得當次快照的元素 token，並要求 Cua 確認新值。
3. **連線失敗時**工作停止在最近一個已確認的步驟。再次執行會重新連線與擷取視窗，已送出的步驟留待使用者確認。
4. **關閉服務時**先確認沒有進行中的桌面操作，再關閉服務持有的 MCP 連線。Cua daemon 有自己的生命週期。

## macOS 權限與腳本更新

[權限分析模組](../src/permissions.rs) 在查詢腳本所需權限時用 `syn` 解析 Rust 頂層函式，直接從語法估算權限。文字、註解、巢狀函式和其他型別的方法不會觸發同名規則。巨集及條件編譯可能讓靜態估算不完整。CLI 對 WASM 檢查 `input-script` 或舊版 `click-script` 介面，無須實例化或呼叫 `target()`。

| 情境 | 權限檢查 |
|---|---|
| 本機圖片預覽 | 不操作桌面，不要求權限 |
| 視窗清單、`target()` 與定位函式 | 螢幕錄製用於讀取標題與畫面。文字定位在無法取得無障礙樹時使用 Vision。圖像定位直接比對截圖。 |
| 真實執行 `plan()` | 讀取視窗需要螢幕錄製，派送操作另需輔助使用。每步前重查，撤銷後停止。 |

用 `rustomation permissions <script>` 核對腳本需要的權限。用 `cua-driver permissions status` 查看系統權限，或用 `cua-driver permissions grant` 開啟官方引導。

第一版以自己撰寫、信任的腳本為主。**系統權限授予 CuaDriver.app。** 在兩個設定頁都以 Cua Driver 這一列為準，見 [macOS 權限設定](../README.md#macos-權限)。將 `.rs` 原始碼與可重建的 `.wasm` 快取分開存放在 App 套件外。新版本從下一次執行開始生效。

| 情境 | 平台行為 |
| --- | --- |
| 首次使用或使用者撤銷權限 | 透過 [Cua 的權限介面][cua-permissions] 檢查「輔助使用」與「螢幕錄製」。使用者可開啟授權引導，返回後重新檢查。 |
| 增加或修改既有介面的腳本 | CLI 載入新元件並檢查 WIT 是否相容，操作沿用 Cua App 的授權。 |
| 更新 CLI 或服務 | CLI 沿用已登記路徑。工作服務與官方 Cua Driver 各自更新。 |
| 日後開放第三方腳本 | 另行設計可讀取的視窗與允許的操作，限制 WASM 腳本可呼叫的介面。 |

## Rust 腳本介面

Rustomation 主程式與腳本範本共用 [Rust API 方法](../templates/script/src/api.rs)。在專案根目錄執行 `cargo doc --locked --no-deps --open`，再開啟 `script_api` 模組查閱完整介面與範例。完整匯出定義見 [WIT](../templates/script/wit/desktop.wit)。

| WIT world | 元件匯出與 CLI 行為 |
| --- | --- |
| `input-script` | `anchor-text` 回傳選填文字，`actions` 回傳依序執行的 `click`、`double-click`、`scroll`、`drag`、`press-key`、`type-text` 或 `set-value`。未提供定位時以原點規劃鍵盤或設值操作。 |
| `image-anchor` | 選用的 `anchor-image` 匯出，回傳參考 PNG 的位元組。既有文字定位元件沿用原本的匯出。 |
| `click-script` | 舊元件匯出 `planner`。CLI 將 `plan` 回傳的座標逐一轉為點擊，保留原順序。 |

Rust 腳本只需提供 `plan`，回傳 `Result<Vec<Action>, String>` 或舊有的 `Result<Vec<Point>, String>`。範本另支援 `target()`。每批至多 256 步，輸入文字與欄位值合計至多 16 KiB。用戶端和服務都在派送前檢查整批計畫。

鍵盤操作送往指定視窗，實際接收輸入的欄位由 App 焦點決定。服務要求 Cua 回報背景派送，未能確認路徑或派送遭拒就停止，不會重送。按鍵可能沒有畫面變化，效果無從得知時只計為已派送，不保證 App 已接受輸入。

CLI 與 WASM 元件之間的 Rust 綁定由 `wasmtime::component::bindgen!` 在編譯時產生。Rust 標準函式庫可能帶入 WASI 介面。連結 [WASI Preview 2][wasi-linker] 時，Wasmtime 使用[受限的執行環境][wasi-ctx]，不開放本機目錄、外部網路或直接鍵鼠操作。日後若腳本需要根據點擊後的畫面決定下一步，再擴充 WIT 介面。

## 如何選擇視窗

以 Cua Driver 列出候選視窗，用 `rustomation windows --rust` 由唯一結果產生 Rust 條件。執行時再按腳本條件取得唯一符合的視窗。WASM 匯出 `target()`，無法直接取得整份視窗清單。原本的 `click-script` 介面仍有效，新範本另提供 `target-spec` 匯出。實際用法見 [CLI 使用說明](../README.md#使用-cli)。

| 方式 | 適合 | 限制及取捨 |
|---|---|---|
| Cua Driver 的 App 與視窗清單 | 查識別碼、串接工具 | 可先依 App 或 PID 篩選 |
| 產生 Rust 條件時的模糊搜尋 | 第一次尋找目標 | 有多個結果時須縮小條件 |
| 選一個視窗後產生 Rust 條件 | 日常撰寫腳本 | 標題若會變動，需留下穩定片段 |
| 手動指定視窗 ID | 多個相似視窗並存 | ID 僅適用這次開啟的視窗 |
| 跟隨前景視窗或游標 | 臨時操作 | 焦點會漂移，本版不採用 |
| 瀏覽器分頁網址 | 同標題、不同網站 | 需要額外的瀏覽器整合，本版不支援 |

Cua 的 `list_apps` 提供名稱和 Bundle ID。`list_windows` 提供每個視窗的 PID，背景服務透過 macOS 的 `NSRunningApplication` 查該 PID 的 Bundle ID。腳本若已指定 Bundle ID，執行時查不到就視為不符。自動選窗成功後固定 PID、視窗 ID、標題、應用程式與範圍。每次點擊前檢查這份資料，發現變更就停止。

## 驗證腳本

[Rust 到 WASM 的整合測試](../src/run/tests.rs) 以固定的視窗、畫面尺寸和定位點為輸入，觀察規劃與派送記錄。鍵盤和表單範例與 Rustdoc 共用原始碼，直接走腳本編譯和 Wasmtime 載入流程。實際視窗的文字辨識和點位可先用本機截圖透過 `preview --image` 檢查。座標以截圖左上角為原點，Cua 點擊時直接使用該截圖的像素座標。

雙視窗測試直接呼叫 Cua 轉接層，獨立驗證派送方式是否能在前景持續輸入期間保留焦點，並把輸入送往各自的視窗。測試結果適用於該驅動版本、操作和被測 App。正式執行目前仍使用輸入空檔機制。

CLI 每次執行都會擷取視窗並重新規劃，提交後服務再核對截圖尺寸與定位點。執行前的定位比對每軸容許 1 像素。執行中每步檢查取消狀態和目標視窗。等待使用者輸入後，若截圖尺寸相同、定位點每軸偏差不超過 4 像素，且服務重新擷取的定位區像素與執行前核對的畫面完全一致，便可沿用原點擊座標繼續。中止訊息會顯示截圖尺寸或座標的變化。

## 選型依據

| 方案 | 優點 | 取捨 |
| --- | --- | --- |
| **Cua Driver，第一版後端** | 能指定視窗、讀取無障礙樹和截圖，也支援部分背景操作。 | 背景輸入有[平台和應用程式限制][cua-platform]。[視覺辨識擴充][cua-vision]需另裝且已凍結功能開發，因此保留 Vision。 |
| Swift 原生實作 | 已有 Vision 與格子計算，可作為遷移基準。 | 既有 `CGEvent` 流程會移動系統游標，僅適用於 macOS。 |
| [Enigo][enigo] | 適合 Rust 程式直接送出鍵鼠事件。 | 截圖、視窗管理和元素定位要另外整合。第一版先維護一個操作後端，避免兩套點擊行為不一致。 |

以下專案提供外掛設計參考。

| 專案 | 可以借用的做法 | 適用範圍 |
| --- | --- | --- |
| RsClaw | 用 [WIT 定義桌面介面][rs-wit]，由[外掛執行程式檢查操作權限][rs-host]。 | [一般點擊][rs-click]使用 Enigo。若擴充成互動式腳本，可參考它提供給 WASM 外掛的函式。 |
| Robost 0.1.2 | 以 [WASI 標準輸入輸出交換 JSON][robost-host]，方便重播輸入。 | [鍵鼠操作][robost-input]與[模板比對][robost-vision]各自獨立。現階段採用 WIT 提供型別檢查。 |
| [Zellij][zellij] | 將讀取狀態、變更狀態和輸入文字分開授權。 | 適合未來的第三方腳本管理，第一版自有腳本不需額外授權介面。 |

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
[zellij]: https://zellij.dev/documentation/plugin-api-permissions
[cua-click]: https://cua.ai/docs/cua-driver/reference/mcp-tools/click-and-type
[cua-state]: https://cua.ai/docs/cua-driver/reference/mcp-tools/apps-windows-and-screen
[cua-vision]: https://cua.ai/docs/cua-driver/guides/visual-regions
[cua-platform]: https://cua.ai/docs/cua-driver/concepts/platform-support
