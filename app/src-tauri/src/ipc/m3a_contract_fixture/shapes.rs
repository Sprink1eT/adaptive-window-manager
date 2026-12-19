//! M3a 线缆镜像类型与形状校验器（仅测试）：与前端 m3a-auto-fit-mirror.ts 对应。
//! 禁用隐私字段在任何解析路径都先行递归检查（无例外子树）；束缚式响应
//! 只回带 toast 快照，完整 UndoState 只留 main 的 v1 通道。

use serde::{Deserialize, Serialize};

/// 单次连续悬停的暂停上限（毫秒，#214）：契约常量而非线缆字段，没有 60 秒硬上限。
pub(super) const AUTO_FIT_HOLD_PAUSE_CAP_MS: u64 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AutoFitSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) switch_enabled: bool,
    pub(super) paused: bool,
    pub(super) effective_enabled: bool,
    pub(super) state_version: u64,
    pub(super) changed_at_ms: u64,
}

/// 适配后窗口尺寸（逻辑像素正整数）。只允许出现于 fittedSize 内，
/// 且该对象只许 width/height 两字段（解析时精确核对键集）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FittedSize {
    pub(super) width: u64,
    pub(super) height: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AutoFitToastPhase {
    Shown,
    Consumed,
    Expired,
    Superseded,
    UndoFailed,
    Closed,
}

/// 撤销失败的最小脱敏分类：只由既有 lastFailure.reasonCode 经契约映射表
/// 产生，原始码与错误详情绝不进入提示窗形状（见 failure_category_for_reason_code）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FailureCategory {
    WindowClosed,
    BlockedBySystem,
    MovedByUser,
    Unknown,
}

/// 契约映射表（与样例 failure_category_mapping 逐项对拍，缺失/未识别一律 Unknown）。
/// 表内码据 wm-win 的 window_restore/window_write 与运行时 win32_backend 的
/// 实发稳定码核对，并含既有权限类码；`state_mismatch`/`identity_mismatch`/
/// `hidden`/`cloaked`/`api_failure` 在表中显式映射为 Unknown——它们只证明
/// 状态、身份或可见性不符，不能证明用户移动，严禁归 MovedByUser；
/// 只有专属明确码 `moved_by_user` 才可归 MovedByUser。
pub(super) fn failure_category_for_reason_code(reason_code: Option<&str>) -> FailureCategory {
    match reason_code {
        Some("window_gone" | "window_not_found" | "process_gone") => FailureCategory::WindowClosed,
        Some(
            "elevated_window"
            | "blocked_by_uipi"
            | "access_denied"
            | "snapshot_access_denied"
            | "permission_denied"
            | "restore_blocked",
        ) => FailureCategory::BlockedBySystem,
        Some("moved_by_user") => FailureCategory::MovedByUser,
        Some("state_mismatch" | "identity_mismatch" | "hidden" | "cloaked" | "api_failure") => {
            FailureCategory::Unknown
        }
        _ => FailureCategory::Unknown,
    }
}

/// 一次连续悬停的暂停记录（#214）：精确键集，只在 held=true 时出现。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AutoFitToastHold {
    pub(super) started_at_ms: u64,
    pub(super) resume_at_ms: u64,
    pub(super) remaining_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AutoFitToastSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) toast_seq: u64,
    pub(super) undo_token: String,
    pub(super) revision: u64,
    pub(super) phase: AutoFitToastPhase,
    pub(super) held: bool,
    pub(super) issued_at_ms: u64,
    /// 失败保留态（undo_failed）恒 None：不自动超时，优先于硬上限。
    pub(super) expires_at_ms: Option<u64>,
    pub(super) affected_count: u64,
    pub(super) changed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fitted_size: Option<FittedSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) failure_category: Option<FailureCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) hold: Option<AutoFitToastHold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) lifetime_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) dismissed: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UndoAutoFitToastRequest {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) undo_token: String,
    pub(super) expected_revision: u64,
}

/// open_main_for_undo 与撤销请求同形（绑定同一轮提示的期望值）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OpenMainForUndoRequest {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) undo_token: String,
    pub(super) expected_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AutoFitHoldAction {
    Hold,
    Release,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetAutoFitToastHoldRequest {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) undo_token: String,
    pub(super) expected_revision: u64,
    pub(super) action: AutoFitHoldAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum UndoAutoFitToastResult {
    Undone,
    UndoFailedRetryRequired,
    AlreadyConsumed,
    Expired,
    Superseded,
    StaleState,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UndoAutoFitToastResponse {
    pub(super) result: UndoAutoFitToastResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AutoFitHoldResult {
    Held,
    AlreadyHeld,
    Released,
    AlreadyReleased,
    Expired,
    Superseded,
    AlreadyConsumed,
    StaleState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetAutoFitToastHoldResponse {
    pub(super) result: AutoFitHoldResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum OpenMainForUndoResult {
    Opened,
    NotFailed,
    Expired,
    Superseded,
    StaleState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OpenMainForUndoResponse {
    pub(super) result: OpenMainForUndoResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

/// 逐卡关闭请求与响应（#214）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DismissAutoFitToastRequest {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) undo_token: String,
    pub(super) expected_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DismissAutoFitToastResult {
    Dismissed,
    AlreadyDismissed,
    AlreadyEnded,
    StaleState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DismissAutoFitToastResponse {
    pub(super) result: DismissAutoFitToastResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

/// 提示面续租请求与响应（#214）：水位两项都 ≥1，响应只有 result。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RenewToastSurfaceLeaseRequest {
    pub(super) session_id: String,
    pub(super) last_toast_seq: u64,
    pub(super) last_revision: u64,
    pub(super) surface_epoch: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RenewToastSurfaceLeaseResult {
    Renewed,
    NotNeeded,
    StaleState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RenewToastSurfaceLeaseResponse {
    pub(super) result: RenewToastSurfaceLeaseResult,
}

/// 空面报告水位：前端已观察到的最高 (toastSeq, revision)，只许同时为 0 或同时 ≥1。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReportToastSurfaceEmptyRequest {
    pub(super) session_id: String,
    pub(super) last_toast_seq: u64,
    pub(super) last_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReportToastSurfaceEmptyResult {
    Hidden,
    StillActive,
    StaleState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReportToastSurfaceEmptyResponse {
    pub(super) result: ReportToastSurfaceEmptyResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetAutoFitStateResponse {
    pub(super) auto_fit_state: AutoFitSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetAutoFitToastStateResponse {
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

pub(super) const FORBIDDEN_FIELDS: [&str; 38] = [
    "title",
    "windowTitle",
    "appName",
    "appId",
    "appPath",
    "path",
    "url",
    "hwnd",
    "pid",
    "processId",
    "handle",
    "windowId",
    "visibleBounds",
    "iconUrl",
    "iconPath",
    "previewRef",
    "screenshot",
    "screenshotPath",
    "uia",
    "keyContent",
    "contentText",
    "x",
    "y",
    "left",
    "top",
    "right",
    "bottom",
    "position",
    "origin",
    "bounds",
    "rect",
    "workArea",
    "screenSize",
    "monitorRect",
    "appKey",
    "undoState",
    "lastFailure",
    "reasonCode",
];

mod parse;

pub(super) use parse::{
    parse_auto_fit, parse_auto_fit_toast, parse_dismiss_request, parse_dismiss_response,
    parse_empty_m3a_request, parse_get_auto_fit_state_response,
    parse_get_auto_fit_toast_state_response, parse_hold_request, parse_hold_response,
    parse_open_main_request, parse_open_main_response, parse_renew_lease_request,
    parse_renew_lease_response, parse_report_toast_surface_empty_request,
    parse_report_toast_surface_empty_response, parse_undo_request, parse_undo_response,
};
