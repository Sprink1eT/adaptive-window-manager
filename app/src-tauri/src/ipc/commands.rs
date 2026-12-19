//! Tauri 命令入口：8 个命令接线到 83c 运行时协调器，握手保留原实现，
//! `list_windows` 保持 `not_implemented`（窗口枚举不在本任务范围）。
//!
//! 请求参数一律收 `serde_json::Value`、进命令体后再反序列化：
//! Tauri 框架层对反序列化失败默认回纯字符串，进不了统一错误类型，
//! 在体内转成 `invalid_argument` 才能兑现契约的错误形状（审查 P2-2）。

use serde::de::DeserializeOwned;
use tauri::State;

use super::auto_fit::{
    require_caller, AutoFitAction, DismissAutoFitToastRequest, DismissAutoFitToastResponse,
    GetAutoFitStateResponse, GetAutoFitToastStateRequest, GetAutoFitToastStateResponse,
    OpenMainForUndoRequest, OpenMainForUndoResponse, RenewToastSurfaceLeaseRequest,
    RenewToastSurfaceLeaseResponse, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResponse, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse,
    UndoAutoFitToastRequest, UndoAutoFitToastResponse, MAIN_WINDOW_LABEL,
};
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

/// M3a 请求解析：先递归拒收禁用字段（防 windowId/reasonCode 类旁路夹带），
/// 再走与 v1 同源的体内反序列化；调用窗鉴权在各命令最先行（检查顺序 ①②）。
fn parse_m3a_request<T>(request: serde_json::Value) -> Result<T, IpcError>
where
    T: DeserializeOwned,
{
    super::auto_fit::reject_forbidden_fields(&request)?;
    parse_request(request)
}

/// 撤销四命令（完整 UndoState 只许 main）：框架标签不是 main 直接拒绝，
/// 且在读任何状态、解析请求之前（检查顺序 ① 先于形状与状态读取）。
fn require_main_caller(window: &tauri::Window) -> Result<(), IpcError> {
    require_caller(window.label(), MAIN_WINDOW_LABEL)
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

/// 撤销历史状态：直接映射 76 摘要与失败项。完整 UndoState 只许 main 调用。
#[tauri::command]
pub fn get_undo_state(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<UndoState, IpcError> {
    require_main_caller(&window)?;
    let _request: EmptyRequest = parse_request(request)?;
    runtime.undo_state_ipc()
}

/// 撤销最近一组：真实恢复全程执行后返回终态（中途相位经事件发射）。
/// 恢复会调可能阻塞的 Win32 写窗，故迁入 `spawn_blocking` 避免阻塞异步执行线程。
#[tauri::command]
pub async fn undo_last(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<UndoLastResponse, IpcError> {
    require_main_caller(&window)?;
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
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<RetryUndoResponse, IpcError> {
    require_main_caller(&window)?;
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
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<AbandonUndoResponse, IpcError> {
    require_main_caller(&window)?;
    let _request: EmptyRequest = parse_request(request)?;
    let (undo_state, abandoned_window_ids) = runtime.execute_abandon_undo()?;
    Ok(AbandonUndoResponse {
        undo_state,
        abandoned_window_ids,
    })
}

/// M3a 开关快照（只读拉取）：仅 main 可调，鉴权先于形状与读状态。
#[tauri::command]
pub fn get_auto_fit_state(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<GetAutoFitStateResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::GetAutoFitState.allowed_label(),
    )?;
    let _request: EmptyRequest = parse_m3a_request(request)?;
    let auto_fit_state = runtime.auto_fit_snapshot_ipc();
    auto_fit_state.validate()?;
    Ok(GetAutoFitStateResponse { auto_fit_state })
}

/// M3a 提示快照拉取：仅 auto-fit-toast 可调；回最新一轮（含墓碑）或 null。
#[tauri::command]
pub fn get_auto_fit_toast_state(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<GetAutoFitToastStateResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::GetAutoFitToastState.allowed_label(),
    )?;
    let request: GetAutoFitToastStateRequest = parse_m3a_request(request)?;
    request.validate()?;
    let response = runtime.auto_fit_toast_reconnect_ipc(request.surface_epoch.as_deref());
    if let Some(snapshot) = &response.toast {
        snapshot.validate()?;
    }
    if let Some(failures) = &response.retained_failures {
        for snapshot in failures {
            snapshot.validate()?;
        }
    }
    Ok(response)
}

/// M3a 绑定撤销：仅 auto-fit-toast 可调；只撤提示绑定的那一组已提交历史，
/// 响应只回提示快照（绝不回带完整 UndoState）。恢复全程迁入阻塞线程。
#[tauri::command]
pub async fn undo_auto_fit_toast(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<UndoAutoFitToastResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::UndoAutoFitToast.allowed_label(),
    )?;
    let request: UndoAutoFitToastRequest = parse_m3a_request(request)?;
    request.validate()?;
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || runtime.undo_auto_fit_toast_ipc(&request))
        .await
        .map_err(|_| IpcError::internal())?
}

/// M3a 悬停保活：仅 auto-fit-toast 可调；时刻全由后端时钟裁决。
#[tauri::command]
pub fn set_auto_fit_toast_hold(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<SetAutoFitToastHoldResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::SetAutoFitToastHold.allowed_label(),
    )?;
    let request: SetAutoFitToastHoldRequest = parse_m3a_request(request)?;
    request.validate()?;
    Ok(runtime.set_auto_fit_toast_hold_ipc(&request))
}

fn parse_toast_surface_empty(
    caller: &str,
    request: serde_json::Value,
) -> Result<ReportToastSurfaceEmptyRequest, IpcError> {
    require_caller(
        caller,
        AutoFitAction::ReportToastSurfaceEmpty.allowed_label(),
    )?;
    if !request.is_object() {
        return Err(IpcError::invalid_argument(
            "request",
            "invalid_request_shape",
        ));
    }
    let request: ReportToastSurfaceEmptyRequest = parse_m3a_request(request)
        .map_err(|_| IpcError::invalid_argument("request", "invalid_request_shape"))?;
    request.validate()?;
    Ok(request)
}

#[cfg(test)]
#[test]
fn 空面通知先验调用窗再校验形状与递归禁用字段() {
    use serde_json::{json, to_value};

    let forbidden = json!({
        "sessionId": "session-1", "lastToastSeq": 1, "lastRevision": 1,
        "extension": [{"windowId": "private-window"}]
    });
    for caller in ["main", "group-tab", "other-view"] {
        let error = parse_toast_surface_empty(caller, forbidden.clone()).unwrap_err();
        assert_eq!(
            to_value(error).unwrap(),
            json!({"code": "invalid_argument", "message": "请求不合契约", "field": "caller", "reason": "unauthorized_caller"})
        );
    }
    let malformed = [
        json!({"sessionId":"session-1", "lastToastSeq":1, "lastRevision":1}),
        json!({"sessionId":"session-1", "lastToastSeq":1, "lastRevision":1, "surfaceEpoch":"bad"}),
        forbidden,
        json!(["session-1", 1, 1]),
        json!({"surfaceEpoch":"11111111111111111111111111111111", "sessionId": "", "lastToastSeq": 0, "lastRevision": 0}),
        json!({"surfaceEpoch":"11111111111111111111111111111111", "sessionId": "session-1", "lastToastSeq": 0, "lastRevision": 1}),
        json!({"surfaceEpoch":"11111111111111111111111111111111", "sessionId": "session-1", "lastToastSeq": 1, "lastRevision": 0}),
        json!({"surfaceEpoch":"11111111111111111111111111111111", "sessionId": "session-1", "lastToastSeq": -1, "lastRevision": 1}),
    ];
    for value in malformed {
        let error = parse_toast_surface_empty("auto-fit-toast", value).unwrap_err();
        assert_eq!(
            to_value(error).unwrap(),
            json!({"code": "invalid_argument", "message": "请求不合契约", "field": "request", "reason": "invalid_request_shape"})
        );
    }
    for (seq, revision) in [(0, 0), (2, 3)] {
        let parsed = parse_toast_surface_empty(
            "auto-fit-toast",
            json!({"surfaceEpoch":"11111111111111111111111111111111", "sessionId": "session-1", "lastToastSeq": seq, "lastRevision": revision}),
        )
        .unwrap();
        assert_eq!(
            (parsed.last_toast_seq, parsed.last_revision),
            (seq, revision)
        );
    }
}

/// 仅提示窗可报告空面；托管层在主线程复核后执行不激活隐藏。
#[tauri::command]
pub async fn report_toast_surface_empty(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<ReportToastSurfaceEmptyResponse, IpcError> {
    let request = parse_toast_surface_empty(window.label(), request)?;
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || runtime.report_toast_surface_empty_ipc(&request))
        .await
        .map_err(|_| IpcError::internal())?
}

/// M3a 逐卡关闭（#214）：仅 auto-fit-toast 可调；只关展示，不碰撤销记录，
/// 响应只回提示快照。检查顺序 ③–⑨ 在提示服务内。
#[tauri::command]
pub async fn dismiss_auto_fit_toast(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<DismissAutoFitToastResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::DismissAutoFitToast.allowed_label(),
    )?;
    let request: DismissAutoFitToastRequest = parse_m3a_request(request)?;
    request.validate()?;
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let response = runtime.dismiss_auto_fit_toast_ipc(&request);
        response.validate()?;
        Ok(response)
    })
    .await
    .map_err(|_| IpcError::internal())?
}

/// M3a 提示面租约（#214）：仅 auto-fit-toast 可调；只推迟已布防的兜底，
/// 响应只有 result，不回带快照或时刻。
#[tauri::command]
pub async fn renew_toast_surface_lease(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<RenewToastSurfaceLeaseResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::RenewToastSurfaceLease.allowed_label(),
    )?;
    let request: RenewToastSurfaceLeaseRequest = parse_m3a_request(request)?;
    request.validate()?;
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || runtime.renew_toast_surface_lease_ipc(&request))
        .await
        .map_err(|_| IpcError::internal())
}

#[cfg(test)]
#[test]
fn 关闭与续租命令返回异步任务() {
    fn assert_async<F: std::future::Future>(
        _: impl Fn(tauri::Window, serde_json::Value, State<'static, ProductionRuntime>) -> F,
    ) {
    }

    assert_async(dismiss_auto_fit_toast);
    assert_async(renew_toast_surface_lease);
}

/// M3a 打开主窗最小意图：仅 auto-fit-toast 可调；仅当前失败提示且四元组
/// 全合才在主线程创建（若不存在）并显示聚焦 main，绝不激活提示窗、
/// 不自动重试。请求不接受任何导航目标参数（类型里根本没有该字段）。
#[tauri::command]
pub async fn open_main_for_undo(
    window: tauri::Window,
    request: serde_json::Value,
    runtime: State<'_, ProductionRuntime>,
) -> Result<OpenMainForUndoResponse, IpcError> {
    require_caller(
        window.label(),
        AutoFitAction::OpenMainForUndo.allowed_label(),
    )?;
    let request: OpenMainForUndoRequest = parse_m3a_request(request)?;
    request.validate()?;
    let (response, should_open) = runtime.open_main_for_undo_ipc(&request);
    if should_open {
        let runtime = runtime.inner().clone();
        let opened = tauri::async_runtime::spawn_blocking(move || runtime.open_main_window()).await;
        check_main_open(opened)?;
    }
    Ok(response)
}

fn check_main_open(result: tauri::Result<bool>) -> Result<(), IpcError> {
    // 绑定校验只表示允许打开，原生操作与调度都成功后才可回 opened。
    match result {
        Ok(true) => Ok(()),
        Ok(false) | Err(_) => Err(IpcError::internal()),
    }
}

#[test]
fn open_main_requires_native_success() {
    assert!(check_main_open(Ok(true)).is_ok());
    let dispatch_error = tauri::Error::Io(std::io::Error::other("dispatch"));
    for result in [Err(dispatch_error), Ok(false)] {
        assert!(matches!(
            check_main_open(result),
            Err(IpcError::Internal { .. })
        ));
    }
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
