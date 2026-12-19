//! M3a 自动适配生产契约类型（#170，对齐 77 号契约 M3a 节与共享样例
//! `m3a-auto-fit-v1.json`）：开关快照、提示快照、束缚命令请求/响应、
//! 脱敏失败分类与调用窗鉴权。形状与既有测试镜像（m3a_contract_fixture）
//! 同源，但这是生产唯一真源：命令层直接收发这些类型。
//!
//! 隔离要点：提示快照与束缚响应里绝不存在 windowId/reasonCode 类字段
//! （靠类型本身保证，而非发送前记得删）；完整 UndoState 只走 main 的
//! v1 通道，本模块不引用它。

use serde::{Deserialize, Serialize};

use super::error::{contracts_compatible, IpcError, CONTRACT_VERSION};

/// 鉴权/映射/禁用字段面收口在 auto_fit_auth 子模块，此处再导出保单一引用面。
pub use super::auto_fit_auth::{
    failure_category_for_reason_code, logical_fitted_size, reject_forbidden_fields, require_caller,
    AutoFitAction, AUTO_FIT_TOAST_LABEL, FORBIDDEN_FIELDS, MAIN_WINDOW_LABEL,
};

/// 提示初始有效期（毫秒）：签发时 expiresAtMs = issuedAtMs + 本值。
pub const AUTO_FIT_INITIAL_TIMEOUT_MS: u64 = 10_000;
/// 悬停保活硬上限（毫秒）：任何路径下 expiresAtMs 不得超过 issuedAtMs + 本值。
pub const AUTO_FIT_HARD_CAP_MS: u64 = 60_000;
/// 释放悬停后的宽限（毫秒）：release 的新截止为 min(now + 本值, 硬上限)。
pub const AUTO_FIT_RELEASE_GRACE_MS: u64 = 2_000;

/// 开关/暂停快照：get_auto_fit_state 响应与开关事件负载同形。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoFitSnapshot {
    pub contract_version: String,
    pub session_id: String,
    pub switch_enabled: bool,
    pub paused: bool,
    pub effective_enabled: bool,
    pub state_version: u64,
    pub changed_at_ms: u64,
}

impl AutoFitSnapshot {
    /// 跨字段不变量（两端校验器同源）：版本兼容、会话非空、版本 ≥1、有效开关派生。
    pub fn validate(&self) -> Result<(), IpcError> {
        if !contracts_compatible(&self.contract_version, CONTRACT_VERSION) {
            return Err(IpcError::invalid_argument(
                "contractVersion",
                "incompatible_version",
            ));
        }
        if self.session_id.is_empty() || self.state_version == 0 {
            return Err(IpcError::invalid_argument(
                "sessionId",
                "invalid_auto_fit_snapshot",
            ));
        }
        if self.effective_enabled != (self.switch_enabled && !self.paused) {
            return Err(IpcError::invalid_argument(
                "effectiveEnabled",
                "effective_enabled_mismatch",
            ));
        }
        Ok(())
    }
}

/// 适配后窗口尺寸（逻辑像素正整数）。只允许出现于 fittedSize 内，
/// 且该对象只许 width/height 两字段（见 `reject_forbidden_fields` 与
/// 命令层 fittedSize 精确键集复核）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FittedSize {
    pub width: u64,
    pub height: u64,
}

/// 提示相位（终态墓碑：consumed/expired/superseded/closed；undo_failed 为保留态）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitToastPhase {
    Shown,
    Consumed,
    Expired,
    Superseded,
    UndoFailed,
    Closed,
}

/// 撤销失败的最小脱敏分类：只由既有 lastFailure.reasonCode 经契约映射表产生，
/// 原始码与窗口身份绝不进入提示窗形状。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    WindowClosed,
    BlockedBySystem,
    MovedByUser,
    Unknown,
}

/// 提示快照：提示展示的全部跨端信息，只有计数、不透明标识与适配尺寸。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoFitToastSnapshot {
    pub contract_version: String,
    pub session_id: String,
    pub toast_id: String,
    pub toast_seq: u64,
    pub undo_token: String,
    pub revision: u64,
    pub phase: AutoFitToastPhase,
    pub held: bool,
    pub issued_at_ms: u64,
    /// 失败保留态（undo_failed）恒 None：不自动超时，优先于硬上限。
    pub expires_at_ms: Option<u64>,
    pub affected_count: u64,
    pub changed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fitted_size: Option<FittedSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_category: Option<FailureCategory>,
}

impl AutoFitToastSnapshot {
    /// 跨提示判序三元组 (sessionId, toastSeq, revision)：旧隐藏/旧定时器只按它对齐。
    pub fn order_key(&self) -> (&str, u64, u64) {
        (&self.session_id, self.toast_seq, self.revision)
    }

    /// 不变量（两端同源）：身份非空计数为正、失败态与截止/分类互补、
    /// 非失败态截止落在 (issued, issued+cap]、held 当且仅当 shown 且截止在硬上限。
    pub fn validate(&self) -> Result<(), IpcError> {
        let invalid = |field: &str| IpcError::invalid_argument(field, "invalid_toast_snapshot");
        if !contracts_compatible(&self.contract_version, CONTRACT_VERSION) {
            return Err(invalid("contractVersion"));
        }
        if self.session_id.is_empty()
            || self.toast_id.is_empty()
            || self.toast_seq == 0
            || self.undo_token.is_empty()
            || self.revision == 0
            || self.affected_count == 0
        {
            return Err(invalid("toastId"));
        }
        if let Some(size) = &self.fitted_size {
            if size.width == 0 || size.height == 0 {
                return Err(invalid("fittedSize"));
            }
        }
        let failed = self.phase == AutoFitToastPhase::UndoFailed;
        if failed != self.expires_at_ms.is_none() || failed != self.failure_category.is_some() {
            return Err(invalid("failureCategory"));
        }
        match self.expires_at_ms {
            Some(expires) => {
                let cap = self.issued_at_ms + AUTO_FIT_HARD_CAP_MS;
                if expires <= self.issued_at_ms || expires > cap {
                    return Err(invalid("expiresAtMs"));
                }
                if self.held && (self.phase != AutoFitToastPhase::Shown || expires != cap) {
                    return Err(invalid("held"));
                }
            }
            None if self.held => return Err(invalid("held")),
            None => {}
        }
        Ok(())
    }
}

/// 绑定请求基线（undo/open 共用四字段；hold 另带 action）。三者皆为期望值，
/// 不是授权凭据——框架调用方标签才是；会话内再按契约检查顺序逐项核对。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoAutoFitToastRequest {
    pub session_id: String,
    pub toast_id: String,
    pub undo_token: String,
    pub expected_revision: u64,
}

/// open_main_for_undo 与撤销请求同形（只定位、不带任何导航目标参数）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenMainForUndoRequest {
    pub session_id: String,
    pub toast_id: String,
    pub undo_token: String,
    pub expected_revision: u64,
}

/// 悬停动作：进入 hold（续到硬上限）、离开 release（2000ms 与硬上限双封顶）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitHoldAction {
    Hold,
    Release,
}

/// 设悬停请求：束缚四字段 + action；时刻一律后端时钟，前端不带任何时间戳。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAutoFitToastHoldRequest {
    pub session_id: String,
    pub toast_id: String,
    pub undo_token: String,
    pub expected_revision: u64,
    pub action: AutoFitHoldAction,
}

/// 束缚字段形状：会话/提示/令牌非空、期望修订 ≥1（纯形状错误走 invalid_argument）。
fn validate_bound_fields(
    session_id: &str,
    toast_id: &str,
    token: &str,
    revision: u64,
) -> Result<(), IpcError> {
    if session_id.is_empty() || toast_id.is_empty() || token.is_empty() || revision == 0 {
        return Err(IpcError::invalid_argument(
            "request",
            "invalid_request_shape",
        ));
    }
    Ok(())
}

impl UndoAutoFitToastRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_bound_fields(
            &self.session_id,
            &self.toast_id,
            &self.undo_token,
            self.expected_revision,
        )
    }
}

impl OpenMainForUndoRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_bound_fields(
            &self.session_id,
            &self.toast_id,
            &self.undo_token,
            self.expected_revision,
        )
    }
}

impl SetAutoFitToastHoldRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_bound_fields(
            &self.session_id,
            &self.toast_id,
            &self.undo_token,
            self.expected_revision,
        )
    }
}

/// 绑定撤销结果枚举；与快照相位的耦合见响应 validate（两端校验器同源）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoAutoFitToastResult {
    Undone,
    UndoFailedRetryRequired,
    AlreadyConsumed,
    Expired,
    Superseded,
    StaleState,
    Busy,
}

/// 绑定撤销响应：只回处置后提示快照，绝不回带完整 UndoState。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoAutoFitToastResponse {
    pub result: UndoAutoFitToastResult,
    pub toast: Option<AutoFitToastSnapshot>,
}

/// 悬停结果枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitHoldResult {
    Held,
    AlreadyHeld,
    Released,
    AlreadyReleased,
    Expired,
    Superseded,
    AlreadyConsumed,
    StaleState,
}

/// 悬停响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAutoFitToastHoldResponse {
    pub result: AutoFitHoldResult,
    pub toast: Option<AutoFitToastSnapshot>,
}

/// 开主窗结果枚举（仅 undo_failed 且四元组全合才 opened；快照与修订不变）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenMainForUndoResult {
    Opened,
    NotFailed,
    Expired,
    Superseded,
    StaleState,
}

/// 开主窗响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenMainForUndoResponse {
    pub result: OpenMainForUndoResult,
    pub toast: Option<AutoFitToastSnapshot>,
}

/// get_auto_fit_state 响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAutoFitStateResponse {
    pub auto_fit_state: AutoFitSnapshot,
}

/// get_auto_fit_toast_state 响应：null = 本会话从未签发；签发过回最新一轮（含墓碑）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAutoFitToastStateResponse {
    pub toast: Option<AutoFitToastSnapshot>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::toast_height::deserialize_present_epoch"
    )]
    pub surface_epoch: Option<super::toast_height::SurfaceEpoch>,
}

/// 提示窗报告已观察到的空面水位，不携带窗口目标。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportToastSurfaceEmptyRequest {
    pub session_id: String,
    pub last_toast_seq: u64,
    pub last_revision: u64,
}

impl ReportToastSurfaceEmptyRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.session_id.is_empty() || ((self.last_toast_seq == 0) != (self.last_revision == 0)) {
            return Err(IpcError::invalid_argument(
                "request",
                "invalid_request_shape",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportToastSurfaceEmptyResult {
    Hidden,
    StillActive,
    StaleState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportToastSurfaceEmptyResponse {
    pub result: ReportToastSurfaceEmptyResult,
    pub toast: Option<AutoFitToastSnapshot>,
}

#[cfg(test)]
#[test]
fn toast_height_current_pull_roundtrips_surface_epoch() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../ui/src/ipc/fixtures/m3a-toast-height-v1.json"
    ))
    .unwrap();
    for example in ["legacy", "current"] {
        let value = &fixture["get_auto_fit_toast_state"][example];
        let typed: GetAutoFitToastStateResponse = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(typed).unwrap(), *value, "{example}");
    }
}
