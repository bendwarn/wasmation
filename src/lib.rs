//! Shared script model and the local service protocol. Only the service binary
//! contains the live desktop driver.
pub mod compiler;
#[cfg(target_os = "macos")]
pub mod ipc;
#[cfg(target_os = "macos")]
pub mod permissions;
pub mod planner;
pub mod run;
pub mod selector;
#[cfg(target_os = "macos")]
pub mod vision;
