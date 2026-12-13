//! 统一错误枚举与契约版本判定。
//!
//! 错误按 `code` 标签判别，`message` 是可直接展示的泛化中文文案：
//! 不含窗口标题、路径或密钥。前端判分支用 code，不解析文案。

use serde::{Deserialize, Serialize};

use super::types::{
    HandshakeResponse, HotkeyAction, HotkeyDuplicateGroup, HotkeyErrorCode, HotkeyReservedHit,
};

/// 当前契约版本。后端常量、前端常量与共享样例三处必须一致，
/// 任一处被改动，样例对拍测试都会失败。
pub const CONTRACT_VERSION: &str = "1.0.0";

/// 稳定码格式：后端短码（reasonCode、detailCode 等）只许小写字母、数字与下划线，
/// 长度 1..=48。不靠正则，手写逐字节判断，避免为一个格式检查引入依赖。
pub fn is_stable_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// 事件违规原因，与前端 onContractViolation 的 reasonCode 一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractViolationReason {
    /// 版本不可解析或主版本不合。
    IncompatibleVersion,
    /// 负载形状不合契约（字段缺失、枚举未知等）。
    InvalidPayload,
}

/// 一次事件契约违规的可观测报告。只含事件名与字段路径，不含负载内容。
/// 前端经 onContractViolation 回调收到；后端发射点应以同一形状记本机日志。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractViolation {
    pub event_name: String,
    pub field: String,
    pub reason_code: ContractViolationReason,
}

/// 发射前版本检查：与握手同一兼容规则，不兼容时以统一违规形状报告。
/// 本任务无发射点，由接入任务在发送前调用（下方 allow 待接线时去掉）。
#[allow(dead_code)]
pub fn validate_event_version(
    event_name: &str,
    contract_version: &str,
) -> Result<(), ContractViolation> {
    if contracts_compatible(contract_version, CONTRACT_VERSION) {
        Ok(())
    } else {
        Err(ContractViolation {
            event_name: event_name.to_owned(),
            field: "contractVersion".to_owned(),
            reason_code: ContractViolationReason::IncompatibleVersion,
        })
    }
}

/// 解析三段式版本，任一段不是整数或段数不对则返回 None。
pub fn parse_contract_version(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 兼容规则（两端同一纯函数）：主版本必须相等；次/补丁差异只许加法变更，故兼容。
pub fn contracts_compatible(requested: &str, available: &str) -> bool {
    match (
        parse_contract_version(requested),
        parse_contract_version(available),
    ) {
        (Some((req_major, ..)), Some((avail_major, ..))) => req_major == avail_major,
        _ => false,
    }
}

/// 握手纯逻辑：返回后端版本与兼容结论。请求版本不可解析视为不兼容，
/// 不抛错，让前端统一走 incompatible_contract 分支处理。
pub fn handshake_response(requested_contract_version: &str) -> HandshakeResponse {
    HandshakeResponse {
        contract_version: CONTRACT_VERSION.to_owned(),
        compatible: contracts_compatible(requested_contract_version, CONTRACT_VERSION),
    }
}

/// 线缆上的统一错误。变体字段名与共享样例的 errors 数组逐项对应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "code",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum IpcError {
    /// 本任务阶段未接真实实现。command 是命令名，不含参数与用户数据。
    NotImplemented { message: String, command: String },
    /// 契约版本不兼容。expected 是前端期望，actual 是后端实际。
    IncompatibleContract {
        message: String,
        expected: String,
        actual: String,
    },
    /// 字段不合契约。field 是字段名，reason 是稳定短码。
    InvalidArgument {
        message: String,
        field: String,
        reason: String,
    },
    /// 会话标识已失效。
    WindowNotFound { message: String, window_id: String },
    /// 有未完成操作（对齐 76 的 Busy）。
    Busy {
        message: String,
        reason_code: String,
    },
    /// 没有可撤销的已提交组（对齐 76 的 Empty）。
    UndoEmpty { message: String },
    /// 热键弦解析失败。reason_code 是 HotkeyErrorCode（78 的 HotkeyError 变体映射）。
    HotkeyInvalidChord {
        message: String,
        action: HotkeyAction,
        chord: String,
        reason_code: HotkeyErrorCode,
    },
    /// 整张目标表内部重复（78 的 RebindError::TargetDuplicates 映射）。
    HotkeyTargetDuplicates {
        message: String,
        groups: Vec<HotkeyDuplicateGroup>,
    },
    /// 命中保留组合（78 的 RebindError::TargetReserved 映射）。
    /// 保留组合不是动作，明细里没有冲突动作字段，不编造。
    HotkeyTargetReserved {
        message: String,
        hits: Vec<HotkeyReservedHit>,
    },
    /// 其他后端失败，不回传内部错误文本。
    Internal { message: String },
}

// 全量构造器供后续接入任务使用；本任务只有 not_implemented 在生产路径上被调用。
#[allow(dead_code)]
impl IpcError {
    pub fn not_implemented(command: &str) -> Self {
        Self::NotImplemented {
            message: "该命令尚未接入真实实现".to_owned(),
            command: command.to_owned(),
        }
    }

    pub fn incompatible_contract(expected: &str, actual: &str) -> Self {
        Self::IncompatibleContract {
            message: "前后端契约版本不兼容".to_owned(),
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        }
    }

    pub fn invalid_argument(field: &str, reason: &str) -> Self {
        Self::InvalidArgument {
            message: "请求不合契约".to_owned(),
            field: field.to_owned(),
            reason: reason.to_owned(),
        }
    }

    pub fn window_not_found(window_id: &str) -> Self {
        Self::WindowNotFound {
            message: "窗口已不存在".to_owned(),
            window_id: window_id.to_owned(),
        }
    }

    pub fn busy(reason_code: &str) -> Self {
        Self::Busy {
            message: "有未完成的操作".to_owned(),
            reason_code: reason_code.to_owned(),
        }
    }

    pub fn undo_empty() -> Self {
        Self::UndoEmpty {
            message: "没有可撤销的操作".to_owned(),
        }
    }

    pub fn hotkey_invalid_chord(
        action: HotkeyAction,
        chord: &str,
        reason_code: HotkeyErrorCode,
    ) -> Self {
        Self::HotkeyInvalidChord {
            message: "快捷键格式不正确".to_owned(),
            action,
            chord: chord.to_owned(),
            reason_code,
        }
    }

    pub fn hotkey_target_duplicates(groups: Vec<HotkeyDuplicateGroup>) -> Self {
        Self::HotkeyTargetDuplicates {
            message: "目标绑定表存在重复的快捷键".to_owned(),
            groups,
        }
    }

    pub fn hotkey_target_reserved(hits: Vec<HotkeyReservedHit>) -> Self {
        Self::HotkeyTargetReserved {
            message: "快捷键与系统保留组合冲突".to_owned(),
            hits,
        }
    }

    pub fn internal() -> Self {
        Self::Internal {
            message: "内部错误".to_owned(),
        }
    }
}

impl IpcError {
    /// 自身载荷格式校验：稳定码字段必须合格式（两端同源）。
    /// 名字叫 validate 而返回 IpcError 是为了在事件校验里直接向上抛同一形状。
    #[allow(dead_code)]
    pub fn validate(&self) -> Result<(), IpcError> {
        if let Self::Busy { reason_code, .. } = self {
            if !is_stable_code(reason_code) {
                return Err(IpcError::invalid_argument(
                    "reasonCode",
                    "invalid_reason_code",
                ));
            }
        }
        Ok(())
    }
}

impl std::fmt::Display for IpcError {
    /// 只输出泛化文案，日志记录错误时按规则不得带窗口标题或用户数据。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::NotImplemented { message, .. }
            | Self::IncompatibleContract { message, .. }
            | Self::InvalidArgument { message, .. }
            | Self::WindowNotFound { message, .. }
            | Self::Busy { message, .. }
            | Self::UndoEmpty { message }
            | Self::HotkeyInvalidChord { message, .. }
            | Self::HotkeyTargetDuplicates { message, .. }
            | Self::HotkeyTargetReserved { message, .. }
            | Self::Internal { message } => message,
        };
        f.write_str(message)
    }
}

impl std::error::Error for IpcError {}
