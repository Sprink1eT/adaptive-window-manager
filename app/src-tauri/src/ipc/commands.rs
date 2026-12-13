//! Tauri 命令入口。本任务只注册签名：握手返回真实判定，
//! 其余命令统一返回 not_implemented，不接任何平台调用、不动窗口。
//! 后续任务接入 75/76/78 时只替换函数体，线缆形状不变。

use super::error::{handshake_response, IpcError};
use super::types::{
    EmptyRequest, GetSettingsResponse, HandshakeRequest, HandshakeResponse,
    ListHotkeyBindingsResponse, ListWindowsResponse, SetHotkeyBindingsRequest,
    SetHotkeyBindingsResponse, SetSettingsRequest, SetSettingsResponse, UndoLastResponse,
    UndoState,
};

/// 契约握手：前端启动第一件事。返回类型化结果而不抛错，
/// 兼容与否由前端据此决定是否继续跑业务调用。
#[tauri::command]
pub fn ipc_handshake(request: HandshakeRequest) -> Result<HandshakeResponse, IpcError> {
    Ok(handshake_response(&request.requested_contract_version))
}

/// 窗口列表。真实实现由窗口快照接入任务填充（75 的身份与可见框语义）。
#[tauri::command]
pub fn list_windows(_request: EmptyRequest) -> Result<ListWindowsResponse, IpcError> {
    Err(IpcError::not_implemented("list_windows"))
}

/// 撤销历史状态。真实状态由 76 的事务式撤销历史映射而来。
#[tauri::command]
pub fn get_undo_state(_request: EmptyRequest) -> Result<UndoState, IpcError> {
    Err(IpcError::not_implemented("get_undo_state"))
}

/// 撤销最近一组。待决/恢复中应返回 busy，无历史应返回 undo_empty（后续接入时落实）。
#[tauri::command]
pub fn undo_last(_request: EmptyRequest) -> Result<UndoLastResponse, IpcError> {
    Err(IpcError::not_implemented("undo_last"))
}

/// 当前热键绑定。规范化与冲突检测的真实逻辑归任务 78。
#[tauri::command]
pub fn list_hotkey_bindings(
    _request: EmptyRequest,
) -> Result<ListHotkeyBindingsResponse, IpcError> {
    Err(IpcError::not_implemented("list_hotkey_bindings"))
}

/// 整表设置热键绑定。真实路径走 78 的 plan_rebind：
/// 目标重复/保留命中/弦非法以类型化错误拒绝，注册失败按回滚步骤恢复后以结果返回。
#[tauri::command]
pub fn set_hotkey_bindings(
    _request: SetHotkeyBindingsRequest,
) -> Result<SetHotkeyBindingsResponse, IpcError> {
    Err(IpcError::not_implemented("set_hotkey_bindings"))
}

/// 读取设置。持久化归设置存储任务，本命令只定形状。
#[tauri::command]
pub fn get_settings(_request: EmptyRequest) -> Result<GetSettingsResponse, IpcError> {
    Err(IpcError::not_implemented("get_settings"))
}

/// 写入整份设置并返回落盘回读值。
#[tauri::command]
pub fn set_settings(_request: SetSettingsRequest) -> Result<SetSettingsResponse, IpcError> {
    Err(IpcError::not_implemented("set_settings"))
}
