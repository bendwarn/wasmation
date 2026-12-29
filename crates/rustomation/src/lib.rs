//! # Rustomation 宿主 API
//!
//! 腳本作者請在專案根目錄執行
//! `cargo doc -p rustomation-script --no-deps --open`
//! 閱讀 **rustomation_script**，包含選窗、按鍵、輸入文字與點擊的完整範例。
//!
//! 宿主透過 [`compiler`] 編譯 Rust，使用 [`planner::Runtime`] 載入 WASM。
//! [`run::Job`] 產生 [`run::Preview`]，依序列出 [`planner::Action`]。
//! [`input::Chord`] 負責解析快捷鍵。[選窗條件](selector) 只比對宿主已取得的視窗。
//! macOS 用戶端透過本機 socket 提交計畫，Rustomation Service 交由官方 CuaDriver.app 操作桌面。
pub mod compiler;
pub mod input;
#[cfg(target_os = "macos")]
pub mod ipc;
#[cfg(target_os = "macos")]
pub mod permissions;
pub mod planner;
pub mod run;
pub mod selector;
#[cfg(target_os = "macos")]
pub mod vision;
