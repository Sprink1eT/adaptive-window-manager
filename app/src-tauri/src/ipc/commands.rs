//! Tauri 命令入口。本任务只注册签名：握手返回真实判定，
//! 其余命令统一返回 not_implemented，不接任何平台调用、不动窗口。
//! 后续任务接入 75/76/78 时只替换函数体，线缆形状不变。
//!
//! 请求参数一律收 `serde_json::Value`、进命令体后再反序列化：
//! Tauri 框架层对反序列化失败默认回纯字符串，进不了统一错误类型，
//! 在体内转成 `invalid_argument` 才能兑现契约的错误形状（审查 P2-2）。

use serde::de::DeserializeOwned;

use super::error::{handshake_response, IpcError};
use super::types::{
    AbandonUndoResponse, EmptyRequest, GetSettingsResponse, HandshakeRequest, HandshakeResponse,
    ListHotkeyBindingsResponse, ListWindowsResponse, RetryUndoResponse, SetHotkeyBindingsRequest,
    SetHotkeyBindingsResponse, SetSettingsRequest, SetSettingsResponse, UndoLastResponse,
    UndoState,
};

/// 命令体内反序列化请求：失败统一为形状层 invalid_argument，不回显 serde 细节。
fn parse_request<T>(request: serde_json::Value) -> Result<T, IpcError>
where
    T: DeserializeOwned,
{
    serde_json::from_value(request)
        .map_err(|_| IpcError::invalid_argument("request", "invalid_request_shape"))
}

/// 契约握手：前端启动第一件事。返回类型化结果而不抛错，
/// 兼容与否由前端据此决定是否继续跑业务调用。
#[tauri::command]
pub fn ipc_handshake(request: serde_json::Value) -> Result<HandshakeResponse, IpcError> {
    let request: HandshakeRequest = parse_request(request)?;
    Ok(handshake_response(&request.requested_contract_version))
}

/// 窗口列表。真实实现由窗口快照接入任务填充（75 的身份与可见框语义）。
#[tauri::command]
pub fn list_windows(request: serde_json::Value) -> Result<ListWindowsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("list_windows"))
}

/// 撤销历史状态。真实状态由 76 的事务式撤销历史映射而来。
#[tauri::command]
pub fn get_undo_state(request: serde_json::Value) -> Result<UndoState, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("get_undo_state"))
}

/// 撤销最近一组。待决/恢复/待重试中应返回 busy，无历史应返回 undo_empty（后续接入时落实）。
#[tauri::command]
pub fn undo_last(request: serde_json::Value) -> Result<UndoLastResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("undo_last"))
}

/// 显式重试失败项（76 的 retry）：仅 retry_required 相位可调，
/// 其余相位由接入层按契约返回 undo_empty 或 busy。
#[tauri::command]
pub fn retry_undo(request: serde_json::Value) -> Result<RetryUndoResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("retry_undo"))
}

/// 整批放弃失败项（76 的 abandon）：仅 retry_required 相位可调，
/// 放弃不是成功，响应交还失败窗口标识供后端逐窗记日志。
#[tauri::command]
pub fn abandon_undo(request: serde_json::Value) -> Result<AbandonUndoResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("abandon_undo"))
}

/// 当前热键绑定。规范化与冲突检测的真实逻辑归任务 78。
#[tauri::command]
pub fn list_hotkey_bindings(
    request: serde_json::Value,
) -> Result<ListHotkeyBindingsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("list_hotkey_bindings"))
}

/// 整表设置热键绑定。真实路径走 78 的 plan_rebind：
/// 目标重复/保留命中/弦非法以类型化错误拒绝，注册失败按回滚步骤恢复后以结果返回。
#[tauri::command]
pub fn set_hotkey_bindings(
    request: serde_json::Value,
) -> Result<SetHotkeyBindingsResponse, IpcError> {
    let request: SetHotkeyBindingsRequest = parse_request(request)?;
    request.validate()?;
    Err(IpcError::not_implemented("set_hotkey_bindings"))
}

/// 读取设置。持久化归设置存储任务，本命令只定形状。
#[tauri::command]
pub fn get_settings(request: serde_json::Value) -> Result<GetSettingsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("get_settings"))
}

/// 写入整份设置并返回落盘回读值。
#[tauri::command]
pub fn set_settings(request: serde_json::Value) -> Result<SetSettingsResponse, IpcError> {
    let _request: SetSettingsRequest = parse_request(request)?;
    Err(IpcError::not_implemented("set_settings"))
}
