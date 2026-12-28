//! 前后端 IPC 契约 v1（见 docs/tasks/77-ipc-contract.md）。
//!
//! 本模块是线缆形状的后端一侧：类型、错误、版本判定与命令签名。
//! 本任务不接真实平台调用；后续接入 75/76/78 时只替换命令函数体。

pub mod auto_fit;
pub mod auto_fit_auth;
pub mod commands;
pub mod error;
pub mod settings;
pub mod smart_tray;
pub mod types;

#[cfg(test)]
mod contract_fixture;
#[cfg(test)]
mod m2_contract_fixture;
#[cfg(test)]
mod m3a_contract_fixture;

// 事件名常量与事件负载类型在本任务尚未有发射点（无平台调用），
// 由跨端样例测试锁定形状，接入任务发射事件时去掉下面各处的 dead_code 允许。
#[allow(dead_code)]
/// 窗口集合变化事件名。
pub const EVENT_WINDOWS_CHANGED: &str = "ipc://windows-changed";
#[allow(dead_code)]
/// 撤销状态变化事件名。
pub const EVENT_UNDO_STATE_CHANGED: &str = "ipc://undo-state-changed";
#[allow(dead_code)]
/// 长操作进度事件名。
pub const EVENT_OPERATION_PROGRESS: &str = "ipc://operation-progress";
#[allow(dead_code)]
/// 长操作终态事件名。
pub const EVENT_OPERATION_FINISHED: &str = "ipc://operation-finished";
/// 开关状态变化事件名（只定向投递 main，见 runtime/logging 发射点）。
pub const EVENT_AUTO_FIT_STATE_CHANGED: &str = "ipc://auto-fit-state-changed";
/// 提示变化事件名（只定向投递 auto-fit-toast，绝不广播）。
pub const EVENT_AUTO_FIT_TOAST_CHANGED: &str = "ipc://auto-fit-toast-changed";
