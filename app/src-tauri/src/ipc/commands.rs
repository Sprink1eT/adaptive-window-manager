//! Tauri 命令入口：8 个命令接线到 83c 运行时协调器，握手保留原实现，
//! `list_windows` 保持 `not_implemented`（窗口枚举不在本任务范围）。
//!
//! 请求参数一律收 `serde_json::Value`、进命令体后再反序列化：
//! Tauri 框架层对反序列化失败默认回纯字符串，进不了统一错误类型，
//! 在体内转成 `invalid_argument` 才能兑现契约的错误形状（审查 P2-2）。

use serde::de::DeserializeOwned;
use tauri::State;

use super::error::{handshake_response, IpcError};
use super::types::{
    AbandonUndoResponse, EmptyRequest, GetSettingsResponse, HandshakeRequest, HandshakeResponse,
    ListHotkeyBindingsResponse, ListWindowsResponse, RetryUndoResponse, SetHotkeyBindingsRequest,
    SetHotkeyBindingsResponse, SetSettingsRequest, SetSettingsResponse, UndoLastResponse,
    UndoState,
};
use crate::runtime::ProductionRuntime;

/// 命令体内反序列化请求：失败统一为形状层 invalid_argument，不回显 serde 细节。
fn parse_request<T>(request: serde_json::Value) -> Result<T, IpcError>
where
    T: DeserializeOwned,
{
    serde_json::from_value(request)
        .map_err(|_| IpcError::invalid_argument("request", "invalid_request_shape"))
}

/// 解析整表热键请求并做形状层校验（重复动作拒绝）；执行层不再重复形状判定。
pub fn parse_set_hotkey_bindings_request(
    request: serde_json::Value,
) -> Result<SetHotkeyBindingsRequest, IpcError> {
    let parsed: SetHotkeyBindingsRequest = parse_request(request)?;
    parsed.validate()?;
    Ok(parsed)
}

/// 契约握手：前端启动第一件事。返回类型化结果而不抛错，
/// 兼容与否由前端据此决定是否继续跑业务调用。
#[tauri::command]
pub fn ipc_handshake(request: serde_json::Value) -> Result<HandshakeResponse, IpcError> {
    let request: HandshakeRequest = parse_request(request)?;
    Ok(handshake_response(&request.requested_contract_version))
}

/// 窗口列表。本任务不枚举窗口，保持未实现错误（75 接入由后续任务填充）。
#[tauri::command]
pub fn list_windows(request: serde_json::Value) -> Result<ListWindowsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    Err(IpcError::not_implemented("list_windows"))
}

/// 撤销历史状态：直接映射 76 摘要与失败项。
#[tauri::command]
pub fn get_undo_state(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<UndoState, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    runtime.undo_state_ipc()
}

/// 撤销最近一组：真实恢复全程执行后返回终态（中途相位经事件发射）。
/// 恢复会调可能阻塞的 Win32 写窗，故迁入 `spawn_blocking` 避免阻塞异步执行线程。
#[tauri::command]
pub async fn undo_last(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<UndoLastResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    let runtime = runtime.inner().clone();
    let undo_state = tauri::async_runtime::spawn_blocking(move || runtime.execute_undo_last())
        .await
        .map_err(|_| IpcError::internal())??;
    Ok(UndoLastResponse { undo_state })
}

/// 显式重试失败项：仅 `retry_required` 相位可调，其余按 77 相位表拒绝。
/// 同 `undo_last`：恢复迁入 `spawn_blocking` 执行，并发重入由状态机按 `busy` 拒绝。
#[tauri::command]
pub async fn retry_undo(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<RetryUndoResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    let runtime = runtime.inner().clone();
    let undo_state = tauri::async_runtime::spawn_blocking(move || runtime.execute_retry_undo())
        .await
        .map_err(|_| IpcError::internal())??;
    Ok(RetryUndoResponse { undo_state })
}

/// 整批放弃失败项：响应交还窗口标识，后端已逐窗匿名记日志（不记成功）。
#[tauri::command]
pub fn abandon_undo(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<AbandonUndoResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    let (undo_state, abandoned_window_ids) = runtime.execute_abandon_undo()?;
    Ok(AbandonUndoResponse {
        undo_state,
        abandoned_window_ids,
    })
}

/// 当前已保存热键绑定表（与系统实际注册表分离）。
#[tauri::command]
pub fn list_hotkey_bindings(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<ListHotkeyBindingsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    runtime.list_hotkey_bindings_ipc()
}

/// 整表设置热键绑定：全表校验 → 活跃子集原子重绑 → 落盘回读。
#[tauri::command]
pub fn set_hotkey_bindings(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<SetHotkeyBindingsResponse, IpcError> {
    let request = parse_set_hotkey_bindings_request(request)?;
    runtime.set_hotkey_bindings_ipc(&request)
}

/// 读取落盘设置。
#[tauri::command]
pub fn get_settings(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<GetSettingsResponse, IpcError> {
    let _request: EmptyRequest = parse_request(request)?;
    runtime.get_settings_ipc()
}

/// 写入整份设置并返回落盘回读值。
#[tauri::command]
pub fn set_settings(
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<SetSettingsResponse, IpcError> {
    let request: SetSettingsRequest = parse_request(request)?;
    runtime.set_settings_ipc(&request)
}
