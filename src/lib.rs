//! # Rustomation 核心 API
//!
//! [腳本 API](script_api) 包含選窗、按鍵、輸入文字與點擊的範例。
//!
//! CLI 透過 [`compiler`] 編譯 Rust，使用 [`planner::Runtime`] 載入 WASM。
//! [`run::Job`] 產生 [`run::Preview`]，依序列出 [`planner::Action`]。
//! [`input::Chord`] 負責解析快捷鍵。[選窗條件](selector) 用於比對 CLI 取得的候選視窗。
//! macOS 用戶端透過本機 socket 提交計畫，Rustomation Service 交由官方 CuaDriver.app 操作桌面。
pub mod anchor_image;
pub mod compiler;
pub mod input;
#[cfg(target_os = "macos")]
pub mod ipc;
#[cfg(target_os = "macos")]
pub mod permissions;
pub mod planner;
pub mod run;
pub mod script_api;
pub mod selector;
#[cfg(target_os = "macos")]
pub mod vision;
