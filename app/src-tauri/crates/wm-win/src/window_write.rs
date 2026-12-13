//! 按可见边框写入一个窗口：写前复核身份，写后回读验证。
//!
//! 这是第一个会动真实窗口的模块，因此任何一步都不静默继续：
//! 身份对不上、窗口已关闭、还原不生效、平台拒绝或回读不可信，
//! 都以结构化结果返回并记一条日志，绝不 panic、绝不吞错误。

mod native;
#[cfg(test)]
mod tests;

use native::Win32Write;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HWND};
use wm_core::frame_geometry::{outer_for_visible, FrameMargins, GeometryError, Rect};
use wm_core::window_write::{
    classify_readback, decide_write, should_retry, ReadbackVerdict, ShowState, SkipReason,
    WriteDecision,
};

use crate::window_snapshot::{
    FrameBounds, SnapshotError, WindowFrame, WindowIdentity, WindowSnapshot, WindowState,
};

/// 调用方注入的逐窗日志接口；本模块不写文件、不选具体日志实现。
pub trait WindowWriteLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry);
}

/// 一次写入尝试的日志条目：只含混淆标识与矩形，没有标题字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowWriteLogEntry {
    pub window_log_id: u64,
    pub target: Rect,
    /// 回读可见边框；被拒绝或无可信回读时为 `None`。
    pub actual: Option<Rect>,
    pub outcome: WriteOutcome,
}

/// 写入结果四类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// 回读与目标在容差内（含写前已在目标处的无操作成功）。
    Succeeded { actual: Rect },
    /// 已写入但回读仍超差，如被最小尺寸夹住；附实际矩形供调用方处理。
    Partial { actual: Rect },
    /// 明确拒绝：身份、权限、平台调用或状态原因见变体。
    Rejected { reason: WriteRejectReason },
    /// 主动作出不写：隐藏窗口不显示也不移动。
    Skipped {
        reason: SkipReason,
        actual: Option<Rect>,
    },
}

/// 被拒绝的原因；平台失败带 API 名与 `GetLastError` 码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRejectReason {
    InvalidTarget(GeometryError),
    WindowGone,
    IdentityMismatch,
    Snapshot(SnapshotError),
    AccessDenied {
        api: &'static str,
        last_error: u32,
    },
    ApiFailure {
        api: &'static str,
        last_error: u32,
    },
    /// `SW_RESTORE` 后重读快照仍非普通态（或不可见），绝不对原状态窗口设矩形。
    RestoreNotEffective,
    /// 写后窗口被外部改成最大化/最小化/隐藏，不再对其补写。
    StateChangedDuringWrite,
    /// 已经写入但最终回读失败，没有可信的实际矩形。
    ReadbackFailed(SnapshotError),
}

impl WriteOutcome {
    /// 本次结果能确认的实际可见边框（被拒绝时没有可信回读）。
    pub fn actual(&self) -> Option<Rect> {
        match self {
            WriteOutcome::Succeeded { actual } | WriteOutcome::Partial { actual } => Some(*actual),
            WriteOutcome::Skipped { actual, .. } => *actual,
            WriteOutcome::Rejected { .. } => None,
        }
    }

    /// 稳定码字符串，供日志与上层透传（不是自由文案）。
    pub fn reason_code(&self) -> &'static str {
        match self {
            WriteOutcome::Succeeded { .. } => "succeeded",
            WriteOutcome::Partial { .. } => "partial",
            WriteOutcome::Skipped {
                reason: SkipReason::Hidden,
                ..
            } => "hidden",
            WriteOutcome::Rejected { reason } => reason.code(),
        }
    }
}

impl WriteRejectReason {
    fn code(&self) -> &'static str {
        match self {
            WriteRejectReason::InvalidTarget(_) => "invalid_target",
            WriteRejectReason::WindowGone => "window_gone",
            WriteRejectReason::IdentityMismatch => "identity_mismatch",
            WriteRejectReason::Snapshot(error) => snapshot_code(error),
            WriteRejectReason::AccessDenied { .. } => "access_denied",
            WriteRejectReason::ApiFailure { .. } => "api_failure",
            WriteRejectReason::RestoreNotEffective => "restore_not_effective",
            WriteRejectReason::StateChangedDuringWrite => "state_changed_during_write",
            WriteRejectReason::ReadbackFailed(_) => "readback_failed",
        }
    }
}

fn snapshot_code(error: &SnapshotError) -> &'static str {
    match error {
        SnapshotError::WindowGone => "window_gone",
        SnapshotError::IdentityMismatch => "identity_mismatch",
        SnapshotError::AccessDenied { .. } => "snapshot_access_denied",
        SnapshotError::ApiFailure { .. } => "snapshot_api_failure",
        SnapshotError::PlacementChanged => "snapshot_placement_changed",
        SnapshotError::DpiContext => "dpi_context",
        SnapshotError::UnsupportedShowCommand(_) => "unsupported_show_command",
        SnapshotError::Geometry(_) => "invalid_geometry",
    }
}

/// 平台调用失败的内部信封：带上最后错误码，映射层再分拒绝类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlatformFailure {
    api: &'static str,
    last_error: u32,
}

/// 写路径需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait WriteApi {
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError>;
    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError>;
    fn is_visible(&self, hwnd: HWND) -> bool;
    fn show_restore(&self, hwnd: HWND) -> Result<(), PlatformFailure>;
    fn set_window_pos(&self, hwnd: HWND, outer: Rect) -> Result<(), PlatformFailure>;
}

/// 把一个已核实身份的窗口设到目标可见边框，并回读验证。
///
/// 调用方须在写前已用 75 快照把原状态压入 76 待决组；本函数不碰撤销，
/// 只返回逐窗结果供调用方决定提交子集。每次调用恰记一条日志。
pub fn write_window_rect(
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_with_api(&Win32Write, hwnd, identity, target, logger)
}

fn write_with_api(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    let outcome = run(api, hwnd, identity, target);
    logger.record_window_write(&WindowWriteLogEntry {
        window_log_id: identity.anonymous_log_id(),
        target,
        actual: outcome.actual(),
        outcome,
    });
    outcome
}

fn run(api: &impl WriteApi, hwnd: HWND, identity: &WindowIdentity, target: Rect) -> WriteOutcome {
    // 先做零边距纯校验：无效目标不碰任何平台调用。
    let zero = FrameMargins {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if let Err(error) = outer_for_visible(target, zero) {
        return WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(error),
        };
    }
    let snapshot = match prepare(api, hwnd, identity) {
        Ok(snapshot) => snapshot,
        Err(outcome) => return outcome,
    };
    let Some(frame) = current_frame(&snapshot) else {
        return inconsistent_snapshot();
    };
    // 写前已在容差内的无操作成功：不发平台写，实际矩形如实报给调用方。
    if classify_readback(target, frame.visible) == ReadbackVerdict::WithinTolerance {
        return WriteOutcome::Succeeded {
            actual: frame.visible,
        };
    }
    attempt_write(api, hwnd, identity, target, snapshot)
}

/// 一次尝试的下一步：已定终局，或带着新位置快照再纠正一次。
enum AttemptNext {
    Done(WriteOutcome),
    Retry(WindowSnapshot),
}

fn attempt_write(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    mut snapshot: WindowSnapshot,
) -> WriteOutcome {
    let mut attempts_done = 0;
    loop {
        attempts_done += 1;
        match attempt_once(api, hwnd, identity, target, &snapshot, attempts_done) {
            AttemptNext::Done(outcome) => return outcome,
            AttemptNext::Retry(readback) => snapshot = readback,
        }
    }
}

/// 单次「补偿外框 → SetWindowPos → 复核回读 → 分类」。
fn attempt_once(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    snapshot: &WindowSnapshot,
    attempts_done: u32,
) -> AttemptNext {
    let Some(frame) = current_frame(snapshot) else {
        return AttemptNext::Done(inconsistent_snapshot());
    };
    let outer = match outer_for_visible(target, frame.margins) {
        Ok(outer) => outer,
        Err(error) => {
            return AttemptNext::Done(WriteOutcome::Rejected {
                reason: WriteRejectReason::InvalidTarget(error),
            })
        }
    };
    if let Err(failure) = api.set_window_pos(hwnd, outer) {
        return AttemptNext::Done(WriteOutcome::Rejected {
            reason: reject_from_platform(failure),
        });
    }
    let readback = match readback_after_write(api, hwnd, identity) {
        Ok(snapshot) => snapshot,
        Err(reason) => {
            return AttemptNext::Done(WriteOutcome::Rejected { reason });
        }
    };
    if readback.state != WindowState::Normal || !api.is_visible(hwnd) {
        return AttemptNext::Done(WriteOutcome::Rejected {
            reason: WriteRejectReason::StateChangedDuringWrite,
        });
    }
    let Some(frame) = current_frame(&readback) else {
        return AttemptNext::Done(inconsistent_snapshot());
    };
    let actual = frame.visible;
    if classify_readback(target, actual) == ReadbackVerdict::WithinTolerance {
        return AttemptNext::Done(WriteOutcome::Succeeded { actual });
    }
    if should_retry(target, actual, attempts_done) {
        // 超差且还有次数：用这份新位置快照的边距重设（跨屏/DPI 时尤其需要）。
        AttemptNext::Retry(readback)
    } else {
        AttemptNext::Done(WriteOutcome::Partial { actual })
    }
}

/// 写前准备：复核身份、读快照、按状态决策，必要时还原并重读普通态快照。
fn prepare(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<WindowSnapshot, WriteOutcome> {
    verify(api, hwnd, identity).map_err(|reason| WriteOutcome::Rejected { reason })?;
    let snapshot = verified_snapshot(api, hwnd, identity)
        .map_err(|reason| WriteOutcome::Rejected { reason })?;
    match decide_write(show_state(snapshot.state), api.is_visible(hwnd)) {
        WriteDecision::SkipHidden => Err(WriteOutcome::Skipped {
            reason: SkipReason::Hidden,
            actual: current_visible(&snapshot),
        }),
        WriteDecision::Direct => Ok(snapshot),
        WriteDecision::RestoreThenDirect => {
            restore(api, hwnd, identity).map_err(|reason| WriteOutcome::Rejected { reason })
        }
    }
}

/// 还原最大化/最小化窗口，并以重读到的普通态快照为准，不信调用返回值。
fn restore(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<WindowSnapshot, WriteRejectReason> {
    api.show_restore(hwnd).map_err(reject_from_platform)?;
    verify(api, hwnd, identity)?;
    let snapshot = verified_snapshot(api, hwnd, identity)?;
    if snapshot.state != WindowState::Normal || !api.is_visible(hwnd) {
        return Err(WriteRejectReason::RestoreNotEffective);
    }
    Ok(snapshot)
}

/// 写后身份复核并读回快照；任何一步不可信都不采信其矩形。
fn readback_after_write(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<WindowSnapshot, WriteRejectReason> {
    verify(api, hwnd, identity)?;
    verified_snapshot(api, hwnd, identity).map_err(|reason| match reason {
        // 身份类错误原样上带；其余读取失败统一记为回读失败，细节不丢。
        WriteRejectReason::IdentityMismatch => WriteRejectReason::IdentityMismatch,
        WriteRejectReason::WindowGone => {
            WriteRejectReason::ReadbackFailed(SnapshotError::WindowGone)
        }
        WriteRejectReason::Snapshot(error) => WriteRejectReason::ReadbackFailed(error),
        other => other,
    })
}

fn verify(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<(), WriteRejectReason> {
    api.verify_identity(hwnd, identity)
        .map_err(reject_from_snapshot)
}

/// 读快照并要求其身份与传入令牌全等，堵住复核与读快照之间被替换的窗口。
fn verified_snapshot(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<WindowSnapshot, WriteRejectReason> {
    let snapshot = api.read_snapshot(hwnd).map_err(reject_from_snapshot)?;
    if snapshot.identity != *identity {
        return Err(WriteRejectReason::IdentityMismatch);
    }
    Ok(snapshot)
}

fn reject_from_snapshot(error: SnapshotError) -> WriteRejectReason {
    match error {
        SnapshotError::WindowGone => WriteRejectReason::WindowGone,
        SnapshotError::IdentityMismatch => WriteRejectReason::IdentityMismatch,
        other => WriteRejectReason::Snapshot(other),
    }
}

fn reject_from_platform(failure: PlatformFailure) -> WriteRejectReason {
    if failure.last_error == ERROR_ACCESS_DENIED.0 {
        WriteRejectReason::AccessDenied {
            api: failure.api,
            last_error: failure.last_error,
        }
    } else {
        WriteRejectReason::ApiFailure {
            api: failure.api,
            last_error: failure.last_error,
        }
    }
}

fn inconsistent_snapshot() -> WriteOutcome {
    // 普通态快照按 75 的契约必有当前边框；走到这里说明采样自相矛盾。
    WriteOutcome::Rejected {
        reason: WriteRejectReason::Snapshot(SnapshotError::PlacementChanged),
    }
}

fn show_state(state: WindowState) -> ShowState {
    match state {
        WindowState::Normal => ShowState::Normal,
        WindowState::Maximized => ShowState::Maximized,
        WindowState::Minimized => ShowState::Minimized,
    }
}

fn current_frame(snapshot: &WindowSnapshot) -> Option<FrameBounds> {
    match snapshot.frame {
        WindowFrame::Current(frame) => Some(frame),
        WindowFrame::Minimized { .. } => None,
    }
}

fn current_visible(snapshot: &WindowSnapshot) -> Option<Rect> {
    current_frame(snapshot).map(|frame| frame.visible)
}
