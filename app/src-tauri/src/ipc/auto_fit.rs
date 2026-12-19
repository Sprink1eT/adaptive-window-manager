//! M3a 自动适配生产契约类型（#170，对齐 77 号契约 M3a 节与共享样例
//! `m3a-auto-fit-v1.json`）：开关快照、提示快照、束缚命令请求/响应、
//! 脱敏失败分类与调用窗鉴权。形状与既有测试镜像（m3a_contract_fixture）
//! 同源，但这是生产唯一真源：命令层直接收发这些类型。
//!
//! 隔离要点：提示快照与束缚响应里绝不存在 windowId/reasonCode 类字段
//! （靠类型本身保证，而非发送前记得删）；完整 UndoState 只走 main 的
//! v1 通道，本模块不引用它。

use serde::{Deserialize, Deserializer, Serialize};

use super::error::{contracts_compatible, IpcError, CONTRACT_VERSION};

/// 鉴权/映射/禁用字段面收口在 auto_fit_auth 子模块，此处再导出保单一引用面。
pub use super::auto_fit_auth::{
    failure_category_for_reason_code, logical_fitted_size, reject_forbidden_fields, require_caller,
    AutoFitAction, AUTO_FIT_TOAST_LABEL, FORBIDDEN_FIELDS, MAIN_WINDOW_LABEL,
};

/// 提示初始有效期（毫秒）：签发时 expiresAtMs = issuedAtMs + 本值。
pub const AUTO_FIT_INITIAL_TIMEOUT_MS: u64 = 10_000;
/// 单次连续悬停的暂停上限（毫秒，#214）：hold 时 resumeAtMs = startedAtMs + 本值，
/// 每次悬停单独封顶，没有每卡累计上限，也不再有相对签发时刻的 60 秒硬上限。
pub const AUTO_FIT_HOLD_PAUSE_CAP_MS: u64 = 30_000;
/// 提示面租约宽限（毫秒，#214）：每次有效续租把兜底截止推到至少 now + 本值。
pub const TOAST_SURFACE_LEASE_GRACE_MS: u64 = 15_000;
/// 续租间隔上限（毫秒，#214）：前端在提示面有卡期间至少按此间隔续租，后端不依赖它计时。
pub const TOAST_SURFACE_LEASE_INTERVAL_MAX_MS: u64 = 10_000;
/// 原兜底下限（毫秒）：兜底首次布防仍按原 60000 + 5000，续租只推迟、不提前。
pub const TOAST_FALLBACK_FLOOR_MS: u64 = 65_000;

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

/// 一次连续悬停的暂停记录（#214）：精确键集，只在 held=true 时出现。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutoFitToastHold {
    pub started_at_ms: u64,
    /// 恒为 started_at_ms + 30000：到点后倒数按 expiresAtMs 自动继续。
    pub resume_at_ms: u64,
    /// 进入悬停时冻结的剩余时长（≥1）。
    pub remaining_ms: u64,
}

/// 字段缺省由 serde default 处理，显式 null 则交由字段实际类型拒绝。
fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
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
    /// 失败保留态（undo_failed）恒 None：不自动超时。
    pub expires_at_ms: Option<u64>,
    pub affected_count: u64,
    pub changed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fitted_size: Option<FittedSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_category: Option<FailureCategory>,
    /// 悬停暂停记录（#214）：当且仅当 held=true。
    #[serde(
        default,
        deserialize_with = "deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub hold: Option<AutoFitToastHold>,
    /// 签发时的倒计时总长（#214），只供前端画条；undo_failed 不带。
    #[serde(
        default,
        deserialize_with = "deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub lifetime_ms: Option<u64>,
    /// 用户已关闭本卡展示（#214）：只出现 true，只在 expired / undo_failed / closed 上。
    #[serde(
        default,
        deserialize_with = "deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub dismissed: Option<bool>,
}

impl AutoFitToastSnapshot {
    /// 跨提示判序三元组 (sessionId, toastSeq, revision)：旧隐藏/旧定时器只按它对齐。
    pub fn order_key(&self) -> (&str, u64, u64) {
        (&self.session_id, self.toast_seq, self.revision)
    }

    /// 不变量（两端同源）：身份非空计数为正、失败态与截止/分类互补、非失败态截止晚于签发、
    /// held 当且仅当 shown 且带 hold（#214 起不再有 60 秒硬上限）。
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
        if self
            .expires_at_ms
            .is_some_and(|expires| expires <= self.issued_at_ms)
        {
            return Err(invalid("expiresAtMs"));
        }
        self.validate_hover_fields(&invalid)?;
        self.validate_close_fields(&invalid)
    }

    /// held ↔ hold 同进退，且只能出现在 shown 上；hold 内部算术与截止对齐。
    fn validate_hover_fields(&self, invalid: &dyn Fn(&str) -> IpcError) -> Result<(), IpcError> {
        if self.held != self.hold.is_some() || (self.held && self.phase != AutoFitToastPhase::Shown)
        {
            return Err(invalid("held"));
        }
        let Some(hold) = self.hold else {
            return Ok(());
        };
        let aligned = hold.started_at_ms >= self.issued_at_ms
            && hold.resume_at_ms == hold.started_at_ms + AUTO_FIT_HOLD_PAUSE_CAP_MS
            && hold.remaining_ms >= 1
            && self.expires_at_ms == Some(hold.resume_at_ms + hold.remaining_ms);
        if aligned {
            Ok(())
        } else {
            Err(invalid("hold"))
        }
    }

    /// lifetimeMs 为正且 undo_failed 必无；dismissed 只能是 true 且只在 expired / undo_failed / closed。
    fn validate_close_fields(&self, invalid: &dyn Fn(&str) -> IpcError) -> Result<(), IpcError> {
        if self.lifetime_ms == Some(0)
            || (self.lifetime_ms.is_some() && self.phase == AutoFitToastPhase::UndoFailed)
        {
            return Err(invalid("lifetimeMs"));
        }
        let dismiss_allowed = matches!(
            self.phase,
            AutoFitToastPhase::Expired | AutoFitToastPhase::UndoFailed | AutoFitToastPhase::Closed
        );
        match self.dismissed {
            None => Ok(()),
            Some(true) if dismiss_allowed => Ok(()),
            Some(_) => Err(invalid("dismissed")),
        }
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

/// 悬停动作：进入 hold 暂停倒计时（单次最多 30 秒）、离开 release 接着走剩余时长（#214）。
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

/// 逐卡关闭请求（#214）：与撤销同为绑定四字段，精确键集；只关展示，不碰撤销记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DismissAutoFitToastRequest {
    pub session_id: String,
    pub toast_id: String,
    pub undo_token: String,
    pub expected_revision: u64,
}

impl DismissAutoFitToastRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        validate_bound_fields(
            &self.session_id,
            &self.toast_id,
            &self.undo_token,
            self.expected_revision,
        )
    }
}

/// 关闭结果枚举（见 77 号契约 #214 一节的耦合表）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DismissAutoFitToastResult {
    Dismissed,
    AlreadyDismissed,
    AlreadyEnded,
    StaleState,
}

/// 关闭响应：只回提示快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DismissAutoFitToastResponse {
    pub result: DismissAutoFitToastResult,
    // 要求键存在，仍允许 stale_state 回显式 null。
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub toast: Option<AutoFitToastSnapshot>,
}

impl DismissAutoFitToastResponse {
    /// 结果与快照相位/关闭标记的耦合（两端校验器同源）：
    /// dismissed → 带标记的 expired/undo_failed；already_dismissed → 带标记的 expired/undo_failed/closed；
    /// already_ended → 不带标记的 consumed/expired/superseded/closed；stale_state 不约束。
    pub fn validate(&self) -> Result<(), IpcError> {
        let invalid = || IpcError::invalid_argument("toast", "invalid_dismiss_response");
        if let Some(toast) = &self.toast {
            toast.validate()?;
        }
        let allowed: &[AutoFitToastPhase] = match self.result {
            DismissAutoFitToastResult::StaleState => return Ok(()),
            DismissAutoFitToastResult::Dismissed => {
                &[AutoFitToastPhase::Expired, AutoFitToastPhase::UndoFailed]
            }
            DismissAutoFitToastResult::AlreadyDismissed => &[
                AutoFitToastPhase::Expired,
                AutoFitToastPhase::UndoFailed,
                AutoFitToastPhase::Closed,
            ],
            DismissAutoFitToastResult::AlreadyEnded => &[
                AutoFitToastPhase::Consumed,
                AutoFitToastPhase::Expired,
                AutoFitToastPhase::Superseded,
                AutoFitToastPhase::Closed,
            ],
        };
        let toast = self.toast.as_ref().ok_or_else(invalid)?;
        let wants_mark = self.result != DismissAutoFitToastResult::AlreadyEnded;
        if !allowed.contains(&toast.phase) || (toast.dismissed == Some(true)) != wants_mark {
            return Err(invalid());
        }
        Ok(())
    }
}

/// 提示面续租请求（#214）：水位规则同空面报告，但两项都必须 ≥1，精确键集。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenewToastSurfaceLeaseRequest {
    pub session_id: String,
    pub last_toast_seq: u64,
    pub last_revision: u64,
    pub surface_epoch: String,
}

impl RenewToastSurfaceLeaseRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.session_id.is_empty()
            || self.last_toast_seq == 0
            || self.last_revision == 0
            || !valid_surface_epoch(&self.surface_epoch)
        {
            return Err(IpcError::invalid_argument(
                "request",
                "invalid_request_shape",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewToastSurfaceLeaseResult {
    Renewed,
    NotNeeded,
    StaleState,
}

/// 续租响应只有 result，不回带快照或时刻。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenewToastSurfaceLeaseResponse {
    pub result: RenewToastSurfaceLeaseResult,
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

/// 查询允许旧空请求；新文档必须提交其注入代次，不得由旧文档领取新代。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetAutoFitToastStateRequest {
    #[serde(default, deserialize_with = "deserialize_present")]
    pub surface_epoch: Option<String>,
}

impl GetAutoFitToastStateRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        if self
            .surface_epoch
            .as_ref()
            .is_some_and(|epoch| !valid_surface_epoch(epoch))
        {
            return Err(IpcError::invalid_argument(
                "request",
                "invalid_request_shape",
            ));
        }
        Ok(())
    }
}

fn valid_surface_epoch(epoch: &str) -> bool {
    epoch.len() == 32
        && epoch
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// get_auto_fit_toast_state 响应：null = 本会话从未签发；签发过回最新一轮（含墓碑）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAutoFitToastStateResponse {
    pub toast: Option<AutoFitToastSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_failures: Option<Vec<AutoFitToastSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_epoch: Option<String>,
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
