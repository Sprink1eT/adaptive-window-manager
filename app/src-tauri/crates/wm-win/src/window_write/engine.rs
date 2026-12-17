//! 写入引擎：写前准备、还原、设矩形与回读分类。
//!
//! 平台操作经 `WriteApi` 注入，本文件只做决策与编排，因此 fake
//! 可以脱离真实窗口覆盖每条失败分支（见 `tests`）。

mod auto_fit;
pub(super) use auto_fit::trusted_start;

use super::{
    FailedStage, PlatformFailure, WindowWriteLogger, WriteApi, WriteOutcome, WriteRejectReason,
};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HWND};
use wm_core::frame_geometry::{outer_for_visible, Rect};
use wm_core::window_write::{
    classify_readback, decide_write, should_retry, ReadbackVerdict, ShowState, SkipReason,
    WriteDecision,
};

use crate::window_snapshot::{
    FrameBounds, SnapshotError, WindowFrame, WindowIdentity, WindowSnapshot, WindowState,
};

/// `prepare` 的产物：可直接设矩形的普通态快照，以及它是否来自还原。
pub(super) struct Prepared {
    pub(super) snapshot: WindowSnapshot,
    pub(super) restored: bool,
}

pub(super) fn failed_after_change(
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

pub(super) fn attempt_write(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    prepared: Prepared,
    auto_fit: bool,
    logger: &dyn WindowWriteLogger,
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
            auto_fit,
            attempts_done,
            written_before,
            restored,
        };
        let next = attempt_once(api, hwnd, identity, target, &snapshot, &state, logger);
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
    auto_fit: bool,
    attempts_done: u32,
    written_before: bool,
    restored: bool,
}

fn verify_auto_fit_target(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<(), WriteRejectReason> {
    if api.independent_top_level(hwnd) != Some(true) {
        return Err(WriteRejectReason::UnverifiedTopLevel);
    }
    verify(api, hwnd, identity)
}

/// 单次「补偿外框 → SetWindowPos → 复核回读 → 分类」。
fn attempt_once(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    snapshot: &WindowSnapshot,
    state: &AttemptState,
    logger: &dyn WindowWriteLogger,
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
    // 新窗适配只有一次机会，不用尚未同步的回读推算第二次移动。
    if state.auto_fit {
        return AttemptNext::Done(auto_fit::write_once(
            api, hwnd, identity, target, outer, frame, logger,
        ));
    }
    if !logger.before_position_attempt(identity) {
        return AttemptNext::Done(failed_after_change(
            state.written_before,
            state.restored,
            acceptance_denied(),
            Some(frame.visible),
        ));
    }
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

fn acceptance_denied() -> WriteRejectReason {
    WriteRejectReason::ApiFailure {
        api: "acceptance_guard",
        last_error: 0,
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
        // 已发起过 SetWindowPos 且回读达标，恒为真改动。
        return AttemptNext::Done(WriteOutcome::Succeeded {
            actual,
            changed: true,
        });
    }
    if should_retry(target, actual, attempts_done) {
        // 超差且还有次数：用这份新位置快照的边距重设（跨屏/DPI 时尤其需要）。
        AttemptNext::Retry(readback)
    } else {
        AttemptNext::Done(WriteOutcome::Partial { actual })
    }
}

/// 按已核实身份查提权；命中拦截类结论直接拒绝，绝不静默放行后到写入才报错。
pub(super) fn reject_if_uipi_blocked(
    api: &impl WriteApi,
    identity: &WindowIdentity,
) -> Result<(), WriteOutcome> {
    use crate::elevation::ElevationCheck;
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
pub(super) fn prepare(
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

/// 不还原变体的写前准备：与 `prepare` 同口径复核身份/可见/提权，
/// 但非普通态直接拒绝（#168 自动适配禁走可能抢焦点的 `SW_RESTORE`）。
pub(super) fn prepare_no_restore(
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
        _ => {
            if snapshot.state != WindowState::Normal {
                return Err(WriteOutcome::Rejected {
                    reason: WriteRejectReason::NonNormalState,
                });
            }
            reject_if_uipi_blocked(api, identity)?;
            Ok(Prepared {
                snapshot,
                restored: false,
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
    for _attempt in 0..MAX_RESTORE_ATTEMPTS {
        api.show_restore(hwnd);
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

pub(super) fn verify(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<(), WriteRejectReason> {
    api.verify_identity(hwnd, identity)
        .map_err(reject_from_snapshot)
}

/// 读快照并要求其身份与传入令牌全等，堵住复核与读快照之间被替换的窗口。
pub(super) fn verified_snapshot(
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

fn show_state(state: WindowState) -> ShowState {
    match state {
        WindowState::Normal => ShowState::Normal,
        WindowState::Maximized => ShowState::Maximized,
        WindowState::Minimized => ShowState::Minimized,
    }
}

pub(super) fn current_frame(snapshot: &WindowSnapshot) -> Option<FrameBounds> {
    match snapshot.frame {
        WindowFrame::Current(frame) => Some(frame),
        WindowFrame::Minimized { .. } => None,
    }
}

pub(super) fn current_visible(snapshot: &WindowSnapshot) -> Option<Rect> {
    current_frame(snapshot).map(|frame| frame.visible)
}
