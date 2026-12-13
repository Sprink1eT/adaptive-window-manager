//! 按可见边框写入一个窗口：写前复核身份，写后回读验证。
//!
//! 这是第一个会动真实窗口的模块，因此任何一步都不静默继续：
//! 身份对不上、窗口已关闭、还原不生效、平台拒绝或回读不可信，
//! 都以结构化结果返回并记一条日志，绝不 panic、绝不吞错误。
//!
//! 调用约定：`SetWindowPos` 对无响应窗口可能阻塞调用线程，必须在工作线程
//! 调用（规则 5）。不用 `SWP_ASYNCWINDOWPOS` 异步化，因为本路径要求同一
//! 次调用内立即回读验证，异步会让回读读到旧矩形。还原用的 `SW_RESTORE`
//! 可能激活窗口，与 `SetWindowPos` 的不激活不同，任务书已声明此差异。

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

use crate::elevation::ElevationCheck;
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

/// 已改动窗口后失败的阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedStage {
    /// 还原已发起（可能已把最小化窗口弹成最大化普通态），但设矩形未成功。
    AfterRestore,
    /// 至少一次 `SetWindowPos` 已成功生效，之后失败或状态变化。
    AfterWrite,
}

/// 写入结果：成功/部分/已改动后失败/被拒绝/跳过。
///
/// 与「完全没动」的 `Rejected` 分开的 `FailedAfterChange` 是为了让调用方
/// 不漏回滚：窗口已被还原或移动过时必须计入受影响（见 `counts_as_affected`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// 回读与目标在容差内（含写前已在目标处的无操作成功）。
    Succeeded { actual: Rect },
    /// 已写入但回读仍超差，如被最小尺寸夹住；附实际矩形供调用方处理。
    Partial { actual: Rect },
    /// 窗口已被改动（还原过或写入过）后失败；`actual` 是当前能确认的实际
    /// 可见边框，读不到时为 `None`。调用方须计入受影响并用写前 placement 回滚。
    FailedAfterChange {
        stage: FailedStage,
        reason: WriteRejectReason,
        actual: Option<Rect>,
    },
    /// 完全没动就被拒绝：身份、权限、平台调用或状态原因见变体。
    Rejected { reason: WriteRejectReason },
    /// 主动作出不写：隐藏/cloaked 窗口不显示也不移动。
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
    /// 目标受 UIPI 拦截：完整性级别更高、同级带 UIAccess，或进程打开被拒。
    ElevatedWindow,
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
            WriteOutcome::FailedAfterChange { actual, .. } => *actual,
            WriteOutcome::Rejected { .. } => None,
        }
    }

    /// 调用方（76 提交受影响子集）是否必须把本窗计入受影响。
    ///
    /// 已改动后失败、部分生效与成功都必须计入（漏报会丢撤销）；其中无操作
    /// 成功也保守计入，多报只多一次无害回滚，调用方若想省可比对实际矩形
    /// 与写前可见边框后自行排除。`Rejected`/`Skipped` 保证完全没动，不计入。
    pub fn counts_as_affected(&self) -> bool {
        match self {
            WriteOutcome::Succeeded { .. }
            | WriteOutcome::Partial { .. }
            | WriteOutcome::FailedAfterChange { .. } => true,
            WriteOutcome::Rejected { .. } | WriteOutcome::Skipped { .. } => false,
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
            WriteOutcome::Skipped {
                reason: SkipReason::Cloaked,
                ..
            } => "cloaked",
            WriteOutcome::FailedAfterChange { reason, .. } => reason.code(),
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
            WriteRejectReason::ElevatedWindow => "elevated_window",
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
    fn is_cloaked(&self, hwnd: HWND) -> bool;
    fn show_restore(&self, hwnd: HWND) -> Result<(), PlatformFailure>;
    fn set_window_pos(&self, hwnd: HWND, outer: Rect) -> Result<(), PlatformFailure>;
    /// 写任何东西之前按已核实身份查一次提权/UIPI（只读进程令牌，不动窗口）。
    fn check_elevation(&self, identity: &WindowIdentity) -> ElevationCheck;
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
    let prepared = match prepare(api, hwnd, identity) {
        Ok(prepared) => prepared,
        Err(outcome) => return outcome,
    };
    let Some(frame) = current_frame(&prepared.snapshot) else {
        return inconsistent_snapshot();
    };
    // 写前已在容差内的无操作成功：不发平台写，实际矩形如实报给调用方。
    if classify_readback(target, frame.visible) == ReadbackVerdict::WithinTolerance {
        return WriteOutcome::Succeeded {
            actual: frame.visible,
        };
    }
    attempt_write(api, hwnd, identity, target, prepared)
}

/// `prepare` 的产物：可直接设矩形的普通态快照，以及它是否来自还原。
struct Prepared {
    snapshot: WindowSnapshot,
    restored: bool,
}

fn failed_after_change(
    written_before: bool,
    restored: bool,
    reason: WriteRejectReason,
    actual: Option<Rect>,
) -> WriteOutcome {
    // 已写入过优先报 AfterWrite；只还原过报 AfterRestore；都没动过才是拒绝。
    if written_before {
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason,
            actual,
        }
    } else if restored {
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason,
            actual,
        }
    } else {
        WriteOutcome::Rejected { reason }
    }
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
    prepared: Prepared,
) -> WriteOutcome {
    let Prepared {
        mut snapshot,
        restored,
    } = prepared;
    let mut attempts_done = 0;
    let mut written_before = false;
    loop {
        attempts_done += 1;
        let state = AttemptState {
            attempts_done,
            written_before,
            restored,
        };
        let next = attempt_once(api, hwnd, identity, target, &snapshot, &state);
        match next {
            AttemptNext::Done(outcome) => return outcome,
            AttemptNext::Retry(readback) => {
                // 已有一次成功的 SetWindowPos 在先，后续失败都算已改动后失败，
                // 且首次回读的实际矩形由 Retry 携带的快照保留到下一轮。
                written_before = true;
                snapshot = readback;
            }
        }
    }
}

/// 一轮尝试已走到的阶段，供失败时判定是否已动过窗口。
struct AttemptState {
    attempts_done: u32,
    written_before: bool,
    restored: bool,
}

/// 单次「补偿外框 → SetWindowPos → 复核回读 → 分类」。
fn attempt_once(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    snapshot: &WindowSnapshot,
    state: &AttemptState,
) -> AttemptNext {
    let Some(frame) = current_frame(snapshot) else {
        // 还原/写入后读到自相矛盾的快照：按已改动处理，实际矩形读不到记 None。
        let reason = WriteRejectReason::Snapshot(SnapshotError::PlacementChanged);
        let outcome = failed_after_change(state.written_before, state.restored, reason, None);
        return AttemptNext::Done(outcome);
    };
    let outer = match outer_for_visible(target, frame.margins) {
        Ok(outer) => outer,
        Err(error) => {
            let reason = WriteRejectReason::InvalidTarget(error);
            let actual = current_visible(snapshot);
            let outcome = failed_after_change(state.written_before, state.restored, reason, actual);
            return AttemptNext::Done(outcome);
        }
    };
    if let Err(failure) = api.set_window_pos(hwnd, outer) {
        // SetWindowPos 失败即未生效：首次失败且未还原过是完全没动；
        // 还原过或重试失败时，窗口停留在上一份已核实快照的矩形，照实带上。
        let actual = current_visible(snapshot);
        let outcome = failed_after_change(
            state.written_before,
            state.restored,
            reject_from_platform(failure),
            actual,
        );
        return AttemptNext::Done(outcome);
    }
    match readback_after_write(api, hwnd, identity) {
        Ok(readback) => {
            classify_readback_snapshot(api, hwnd, target, readback, state.attempts_done)
        }
        Err(reason) => {
            // 写已生效但回读不可信：实际矩形读不到，明确记 None 让调用方回滚。
            let outcome = failed_after_change(true, state.restored, reason, None);
            AttemptNext::Done(outcome)
        }
    }
}

/// 对已写入后的回读快照分类：成功、重试、部分生效，或已改动后失败。
fn classify_readback_snapshot(
    api: &impl WriteApi,
    hwnd: HWND,
    target: Rect,
    readback: WindowSnapshot,
    attempts_done: u32,
) -> AttemptNext {
    if readback.state != WindowState::Normal || !api.is_visible(hwnd) {
        let outcome = failed_after_change(
            true,
            false,
            WriteRejectReason::StateChangedDuringWrite,
            current_visible(&readback),
        );
        return AttemptNext::Done(outcome);
    }
    let Some(frame) = current_frame(&readback) else {
        let reason = WriteRejectReason::Snapshot(SnapshotError::PlacementChanged);
        let outcome = failed_after_change(true, false, reason, None);
        return AttemptNext::Done(outcome);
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

/// 按已核实身份查提权；命中拦截类结论直接拒绝，绝不静默放行后到写入才报错。
fn reject_if_uipi_blocked(
    api: &impl WriteApi,
    identity: &WindowIdentity,
) -> Result<(), WriteOutcome> {
    let reason = match api.check_elevation(identity) {
        ElevationCheck::Writable => return Ok(()),
        ElevationCheck::BlockedByUipi { .. } | ElevationCheck::AccessDenied { .. } => {
            WriteRejectReason::ElevatedWindow
        }
        ElevationCheck::ProcessGone => WriteRejectReason::WindowGone,
        ElevationCheck::QueryFailed { api, last_error } => {
            WriteRejectReason::ApiFailure { api, last_error }
        }
    };
    Err(WriteOutcome::Rejected { reason })
}

/// 写前准备：复核身份、读快照、按状态决策，必要时还原并重读普通态快照。
fn prepare(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<Prepared, WriteOutcome> {
    verify(api, hwnd, identity).map_err(|reason| WriteOutcome::Rejected { reason })?;
    let snapshot = verified_snapshot(api, hwnd, identity)
        .map_err(|reason| WriteOutcome::Rejected { reason })?;
    let is_visible = api.is_visible(hwnd);
    let is_cloaked = api.is_cloaked(hwnd);
    match decide_write(show_state(snapshot.state), is_visible, is_cloaked) {
        WriteDecision::SkipHidden => {
            // decide_write 把不可见与 cloaked 都归跳过，这里按实际原因分开报。
            let reason = if !is_visible {
                SkipReason::Hidden
            } else {
                SkipReason::Cloaked
            };
            Err(WriteOutcome::Skipped {
                reason,
                actual: current_visible(&snapshot),
            })
        }
        // 提权预检必须在任何还原/无操作成功/写入之前：先还原最大化提权窗再被拒，
        // 窗口已被惊动且会被误计受影响；位置恰在目标的提权窗也不能假报成功进撤销栈。
        // 隐藏/cloaked 已在上面先跳过，不触发提权检查。
        WriteDecision::Direct => {
            reject_if_uipi_blocked(api, identity)?;
            Ok(Prepared {
                snapshot,
                restored: false,
            })
        }
        WriteDecision::RestoreThenDirect => {
            reject_if_uipi_blocked(api, identity)?;
            restore(api, hwnd, identity).map(|snapshot| Prepared {
                snapshot,
                restored: true,
            })
        }
    }
}

/// 还原次数上限：含一次把「最大化后最小化」窗口先弹回最大化的中间步。
const MAX_RESTORE_ATTEMPTS: usize = 2;

/// 还原最大化/最小化窗口：每步后复核身份并重读快照，以普通态为准。
///
/// 为什么循环而不是一次 `SW_RESTORE`：先最大化再最小化的窗口带有
/// `WPF_RESTORETOMAXIMIZED`，一次还原只会回到最大化，第二次才回普通态；
/// 循环用重读状态判定，不解析 placement.flags，也不必自己把
/// `rcNormalPosition` 在工作区/屏幕坐标之间换算（任务栏在上/左时两者不同），
/// 系统自己完成每一步坐标转换。不改用 `SetWindowPlacement` 直接设
/// showCmd+rcNormalPosition：那要多一层原生调用面，且坐标语义随窗口类型
/// 而变，收益（少一次闪回最大化）不值当本任务的复杂度。
fn restore(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<WindowSnapshot, WriteOutcome> {
    let mut last_actual: Option<Rect> = None;
    for attempt in 0..MAX_RESTORE_ATTEMPTS {
        if let Err(failure) = api.show_restore(hwnd) {
            let reason = reject_from_platform(failure);
            // 第一次还原调用就失败等于没动过；第二次失败时第一次可能已生效。
            return Err(if attempt == 0 {
                WriteOutcome::Rejected { reason }
            } else {
                WriteOutcome::FailedAfterChange {
                    stage: FailedStage::AfterRestore,
                    reason,
                    actual: last_actual,
                }
            });
        }
        // 还原已发起，窗口可能已改变：此后任何失败都按受影响报，实际读不到记 None。
        let touched = |reason| WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason,
            actual: None,
        };
        if let Err(reason) = verify(api, hwnd, identity) {
            return Err(touched(reason));
        }
        let snapshot = match verified_snapshot(api, hwnd, identity) {
            Ok(snapshot) => snapshot,
            Err(reason) => return Err(touched(reason)),
        };
        last_actual = current_visible(&snapshot);
        let visible_now = api.is_visible(hwnd);
        if snapshot.state == WindowState::Normal && visible_now {
            return Ok(snapshot);
        }
        if !visible_now {
            break;
        }
    }
    Err(WriteOutcome::FailedAfterChange {
        stage: FailedStage::AfterRestore,
        reason: WriteRejectReason::RestoreNotEffective,
        actual: last_actual,
    })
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
