//! 撤销恢复执行器：按写前快照把窗口恢复回原状态。
//!
//! 顺序是硬性的：先复核身份，再做提权预检，再查隐藏/cloaked，
//! 最后才按原状态恢复。任何一步确认不了都 Fail-Closed 拒绝，
//! 绝不猜测、绝不部分伪装成功。每次调用恰记一条匿名日志。

mod native;
#[cfg(test)]
mod tests;

use native::Win32Restore;
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;

use crate::elevation::ElevationCheck;
use crate::window_snapshot::{
    WindowFrame, WindowIdentity, WindowPlacement, WindowSnapshot, WindowState,
};
use crate::window_write::{snapshot_code, PlatformFailure, WindowWriteLogger, WriteOutcome};

/// 撤销恢复的逐窗日志接口；本模块不写文件、不选具体日志实现。
pub trait WindowRestoreLogger {
    fn record_window_restore(&self, entry: &WindowRestoreLogEntry);
}

/// 一次恢复尝试的日志条目：只含混淆标识、状态与矩形，没有标题字段，
/// 更没有原始 HWND/PID 或完整进程路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRestoreLogEntry {
    pub window_log_id: u64,
    pub target_state: WindowState,
    /// 目标可见边框；最小化快照本身无可见边框时为 `None`。
    pub target_visible: Option<Rect>,
    pub outcome: RestoreOutcome,
}

/// 恢复结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreOutcome {
    Succeeded {
        actual_state: WindowState,
        actual_visible: Option<Rect>,
    },
    Failed {
        reason: RestoreFailureReason,
    },
}

/// 恢复失败原因。普通态走 `write_window_rect` 时，
/// 其非成功结果原样保留在 `WriteFailed`，绝不洗成成功。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreFailureReason {
    WindowGone,
    IdentityMismatch,
    Snapshot(crate::window_snapshot::SnapshotError),
    /// 目标受提权/UIPI 拦截（82 的 `BlockedByUipi`/`AccessDenied`）。
    ElevatedWindow,
    Hidden,
    Cloaked,
    /// `SetWindowPlacement` 后重读状态与原快照不符。
    StateMismatch,
    ApiFailure {
        api: &'static str,
        last_error: u32,
    },
    WriteFailed(WriteOutcome),
}

impl RestoreOutcome {
    pub fn is_succeeded(&self) -> bool {
        matches!(self, RestoreOutcome::Succeeded { .. })
    }

    /// 稳定码字符串（`^[a-z0-9_]{1,48}$`），供日志与上层透传。
    pub fn reason_code(&self) -> &'static str {
        match self {
            RestoreOutcome::Succeeded { .. } => "succeeded",
            RestoreOutcome::Failed { reason } => reason.code(),
        }
    }
}

impl RestoreFailureReason {
    fn code(&self) -> &'static str {
        match self {
            RestoreFailureReason::WindowGone => "window_gone",
            RestoreFailureReason::IdentityMismatch => "identity_mismatch",
            RestoreFailureReason::Snapshot(error) => snapshot_code(error),
            RestoreFailureReason::ElevatedWindow => "elevated_window",
            RestoreFailureReason::Hidden => "hidden",
            RestoreFailureReason::Cloaked => "cloaked",
            RestoreFailureReason::StateMismatch => "state_mismatch",
            RestoreFailureReason::ApiFailure { .. } => "api_failure",
            // 写入层已发出合法稳定码（含 unchanged/partial 等），直接透传。
            RestoreFailureReason::WriteFailed(outcome) => outcome.reason_code(),
        }
    }
}

/// 恢复路径需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait RestoreApi {
    fn verify_identity(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<(), crate::window_snapshot::SnapshotError>;
    fn read_snapshot(
        &self,
        hwnd: HWND,
    ) -> Result<WindowSnapshot, crate::window_snapshot::SnapshotError>;
    /// 按已核实身份做 82 提权预检；复核失败原样上带快照错误。
    fn check_elevation(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<ElevationCheck, crate::window_snapshot::SnapshotError>;
    fn is_visible(&self, hwnd: HWND) -> bool;
    fn is_cloaked(&self, hwnd: HWND) -> bool;
    fn write_rect(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        target: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> WriteOutcome;
    /// 不还原写入（#168）：默认回退普通写入，真实实现覆盖为不还原路径。
    fn write_rect_no_restore(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        target: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> WriteOutcome {
        self.write_rect(hwnd, identity, target, logger)
    }
    fn set_placement(&self, hwnd: HWND, placement: &WindowPlacement)
        -> Result<(), PlatformFailure>;
}

/// 按写前快照恢复一个窗口；每次调用恰记一条恢复日志。
///
/// 普通态委托 `write_window_rect` 写回原可见矩形；最大化/最小化按原
/// `placement` 调 `SetWindowPlacement` 后重读快照核验三项一致才算成功。
pub fn restore_window_snapshot(
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    restore_with_api(&Win32Restore, hwnd, snapshot, write_logger, restore_logger)
}

/// 不还原恢复：普通态原样以不激活方式写回；非普通态按失败拒绝（#168）。
pub fn restore_window_snapshot_no_restore(
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    restore_no_restore_with_api(&Win32Restore, hwnd, snapshot, write_logger, restore_logger)
}

fn restore_no_restore_with_api(
    api: &impl RestoreApi,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    let outcome = run_restore(api, hwnd, snapshot, write_logger, true);
    restore_logger.record_window_restore(&WindowRestoreLogEntry {
        window_log_id: snapshot.identity.anonymous_log_id(),
        target_state: snapshot.state,
        target_visible: visible_of(snapshot),
        outcome,
    });
    outcome
}

fn restore_with_api(
    api: &impl RestoreApi,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    let outcome = run_restore(api, hwnd, snapshot, write_logger, false);
    restore_logger.record_window_restore(&WindowRestoreLogEntry {
        window_log_id: snapshot.identity.anonymous_log_id(),
        target_state: snapshot.state,
        target_visible: visible_of(snapshot),
        outcome,
    });
    outcome
}

fn run_restore(
    api: &impl RestoreApi,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    no_restore: bool,
) -> RestoreOutcome {
    // 1) 身份复核：窗口没了或已被替身占用都绝不写。
    if let Err(error) = api.verify_identity(hwnd, &snapshot.identity) {
        return failed(map_snapshot_error(error));
    }
    // 2) 提权预检 Fail-Closed：只有确认 Writable 才放行。
    match api.check_elevation(hwnd, &snapshot.identity) {
        Ok(ElevationCheck::Writable) => {}
        Ok(ElevationCheck::BlockedByUipi { .. } | ElevationCheck::AccessDenied { .. }) => {
            return failed(RestoreFailureReason::ElevatedWindow);
        }
        Ok(ElevationCheck::ProcessGone) => {
            return failed(RestoreFailureReason::WindowGone);
        }
        Ok(ElevationCheck::QueryFailed { api, last_error }) => {
            return failed(RestoreFailureReason::ApiFailure { api, last_error });
        }
        Err(error) => return failed(map_snapshot_error(error)),
    }
    // 3) 隐藏/cloaked 先于还原，避免把别桌/隐藏窗突然弹出来。
    if !api.is_visible(hwnd) {
        return failed(RestoreFailureReason::Hidden);
    }
    if api.is_cloaked(hwnd) {
        return failed(RestoreFailureReason::Cloaked);
    }
    // 4) 按原状态恢复；不还原变体对非普通态原样拒绝（自动适配原快照恒普通态）。
    if no_restore && snapshot.state != WindowState::Normal {
        return failed(RestoreFailureReason::Snapshot(
            crate::window_snapshot::SnapshotError::PlacementChanged,
        ));
    }
    match snapshot.state {
        WindowState::Normal => restore_normal(api, hwnd, snapshot, write_logger, no_restore),
        WindowState::Maximized | WindowState::Minimized => restore_placement(api, hwnd, snapshot),
    }
}

fn restore_normal(
    api: &impl RestoreApi,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    no_restore: bool,
) -> RestoreOutcome {
    let Some(target_visible) = visible_of(snapshot) else {
        // 普通态按 75 契约必有当前边框；走到这里说明快照自相矛盾。
        return failed(RestoreFailureReason::Snapshot(
            crate::window_snapshot::SnapshotError::PlacementChanged,
        ));
    };
    let write_outcome = if no_restore {
        api.write_rect_no_restore(hwnd, &snapshot.identity, target_visible, write_logger)
    } else {
        api.write_rect(hwnd, &snapshot.identity, target_visible, write_logger)
    };
    match write_outcome {
        WriteOutcome::Succeeded { actual, .. } => RestoreOutcome::Succeeded {
            actual_state: WindowState::Normal,
            actual_visible: Some(actual),
        },
        // Partial/已改动后失败/拒绝/跳过一律是失败，绝不伪装成功。
        other => failed(RestoreFailureReason::WriteFailed(other)),
    }
}

fn restore_placement(
    api: &impl RestoreApi,
    hwnd: HWND,
    snapshot: &WindowSnapshot,
) -> RestoreOutcome {
    if let Err(failure) = api.set_placement(hwnd, &snapshot.placement) {
        return failed(RestoreFailureReason::ApiFailure {
            api: failure.api,
            last_error: failure.last_error,
        });
    }
    // 写后复核身份并重读快照：身份、状态、rcNormalPosition 三项全等才算恢复。
    if let Err(error) = api.verify_identity(hwnd, &snapshot.identity) {
        return failed(map_snapshot_error(error));
    }
    let readback = match api.read_snapshot(hwnd) {
        Ok(readback) => readback,
        Err(error) => return failed(map_snapshot_error(error)),
    };
    if readback.identity != snapshot.identity
        || readback.state != snapshot.state
        || readback.placement.normal_rect != snapshot.placement.normal_rect
    {
        return failed(RestoreFailureReason::StateMismatch);
    }
    RestoreOutcome::Succeeded {
        actual_state: readback.state,
        actual_visible: visible_of(&readback),
    }
}

fn failed(reason: RestoreFailureReason) -> RestoreOutcome {
    RestoreOutcome::Failed { reason }
}

fn map_snapshot_error(error: crate::window_snapshot::SnapshotError) -> RestoreFailureReason {
    use crate::window_snapshot::SnapshotError;
    match error {
        SnapshotError::WindowGone => RestoreFailureReason::WindowGone,
        SnapshotError::IdentityMismatch => RestoreFailureReason::IdentityMismatch,
        other => RestoreFailureReason::Snapshot(other),
    }
}

fn visible_of(snapshot: &WindowSnapshot) -> Option<Rect> {
    match snapshot.frame {
        WindowFrame::Current(frame) => Some(frame.visible),
        WindowFrame::Minimized { .. } => None,
    }
}
