//! 高层窗口门面：隐藏裸 `HWND`，只收/返快照等安全类型。
//!
//! 为什么必须有这一层：`app/src-tauri` 的运行时协调器不能依赖 `windows`
//! crate，所有真实窗口调用都收口到这里（任务 83c）。本模块只做组合：
//! 前台快照、隐私/提权预检、工作区查询、写入与恢复，失败一律结构化返回。
//! 调用方须在工作线程调用会动窗口的函数（`SetWindowPos` 可能阻塞）。

use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use wm_core::frame_geometry::Rect;

use crate::elevation::{check_identity_elevation, ElevationCheck};
use crate::monitor::{window_monitor_info, window_work_area, MonitorError, MonitorInfo};
use crate::process_privacy::{
    evaluate_privacy_check, query_window_process_name, PrivacyCheckVerdict,
};
use crate::window_restore::{
    restore_window_snapshot, restore_window_snapshot_no_restore, RestoreOutcome,
    WindowRestoreLogger,
};
use crate::window_snapshot::{
    read_window_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowSnapshot,
};
use crate::window_write::{
    snapshot_code, write_auto_fit, write_window_rect, WindowWriteLogger, WriteOutcome,
};

/// 前台窗口快照的结果：空、自身进程、错误都明确分开，调用方按结果 Fail-Closed。
#[derive(Clone, Debug)]
pub enum ForegroundSnapshotResult {
    Captured(WindowSnapshot),
    NoForeground,
    SelfProcess,
    Error(SnapshotError),
}

/// 当前线程是否为每显示器 V2 感知；非 V2 时物理坐标不可信，动窗前必须先核对。
pub fn is_current_thread_pm_v2() -> bool {
    unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .as_bool()
    }
}

/// 取当前前台窗口快照：无前台或前台是本进程自身都不是可动窗口。
pub fn snapshot_foreground_window() -> ForegroundSnapshotResult {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return ForegroundSnapshotResult::NoForeground;
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if tid != 0 && pid != 0 && pid == std::process::id() {
        return ForegroundSnapshotResult::SelfProcess;
    }
    match read_window_snapshot(hwnd) {
        Ok(snapshot) => ForegroundSnapshotResult::Captured(snapshot),
        Err(error) => ForegroundSnapshotResult::Error(error),
    }
}

/// 隐私预检：查进程名（只到 basename）并比对名单，无法确认一律拒绝。
pub fn check_snapshot_privacy(
    snapshot: &WindowSnapshot,
    local_only_apps: &[String],
) -> PrivacyCheckVerdict {
    let query = query_window_process_name(snapshot.identity.hwnd(), &snapshot.identity);
    evaluate_privacy_check(&query, local_only_apps)
}

/// 提权预检：复核失败或非 `Writable` 都按不可写返回，调用方 Fail-Closed。
pub fn check_snapshot_elevation(snapshot: &WindowSnapshot) -> ElevationCheck {
    match check_identity_elevation(snapshot.identity.hwnd(), &snapshot.identity) {
        Ok(check) => check,
        Err(SnapshotError::WindowGone) => ElevationCheck::ProcessGone,
        Err(SnapshotError::AccessDenied { api }) => ElevationCheck::AccessDenied {
            api,
            last_error: ERROR_ACCESS_DENIED.0,
        },
        Err(error) => ElevationCheck::QueryFailed {
            api: snapshot_error_api(&error),
            last_error: 0,
        },
    }
}

/// 快照错误到静态 API 名的映射（只进结构化结果，不进日志自由文本）。
fn snapshot_error_api(error: &SnapshotError) -> &'static str {
    match error {
        SnapshotError::AccessDenied { api } | SnapshotError::ApiFailure { api, .. } => api,
        _ => "VerifyWindowIdentity",
    }
}

/// 窗口所在显示器的工作区物理矩形（`rcWork`），前后复核身份。
pub fn snapshot_work_area(snapshot: &WindowSnapshot) -> Result<Rect, MonitorError> {
    window_work_area(snapshot.identity.hwnd(), &snapshot.identity)
}

/// 把快照窗口写到目标可见边框；写前须已由调用方把快照压入撤销待决组。
pub fn write_snapshot_rect(
    snapshot: &WindowSnapshot,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_window_rect(snapshot.identity.hwnd(), &snapshot.identity, target, logger)
}

/// 按写前快照恢复窗口原状态；每次调用恰记一条写入与一条恢复日志。
pub fn restore_snapshot(
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    restore_window_snapshot(
        snapshot.identity.hwnd(),
        snapshot,
        write_logger,
        restore_logger,
    )
}

/// 不还原恢复门面：自动适配撤销用，非普通态当前窗拒绝而非还原抢焦点（#168）。
pub fn restore_snapshot_no_restore(
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> RestoreOutcome {
    restore_window_snapshot_no_restore(
        snapshot.identity.hwnd(),
        snapshot,
        write_logger,
        restore_logger,
    )
}

/// 快照错误到稳定码的公开映射（供上层把结构化错误落成匿名日志码）。
pub fn snapshot_error_code(error: &SnapshotError) -> &'static str {
    snapshot_code(error)
}

/// 按已核实身份现查当前快照（#168 自动适配对接面）：前后双重核验身份，
/// 句柄被回收或归属漂移时结构化返回错误，绝不返回别窗快照。
pub fn snapshot_for_identity(identity: &WindowIdentity) -> Result<WindowSnapshot, SnapshotError> {
    let hwnd = identity.hwnd();
    verify_window_identity(hwnd, identity)?;
    let snapshot = read_window_snapshot(hwnd)?;
    if snapshot.identity != *identity {
        return Err(SnapshotError::IdentityMismatch);
    }
    Ok(snapshot)
}

/// 新窗适配专用：不还原、不激活，每次设矩形前复核同一独立顶层窗。
pub fn write_snapshot_rect_no_restore(
    snapshot: &WindowSnapshot,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_auto_fit(snapshot, target, logger)
}

/// 快照所属显示器完整信息（不透明键 + 工作区 + DPI），前后复核身份。
pub fn snapshot_monitor_info(snapshot: &WindowSnapshot) -> Result<MonitorInfo, MonitorError> {
    window_monitor_info(snapshot.identity.hwnd(), &snapshot.identity)
}

/// 枚举全部在线显示器信息；非 PMv2 返回空表。
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    crate::monitor::enumerate_monitors()
}

/// 单调毫秒时钟（与观察 tick 同源）。
pub fn monotonic_ms() -> u64 {
    crate::monitor::monotonic_ms()
}

/// 写前全套门禁探针：按已核实身份现查，返回跳过原因或通过材料（#168）。
pub fn probe_identity_gate(
    identity: &WindowIdentity,
    local_only_apps: &[String],
) -> Result<crate::window_observation::GateProbe, crate::window_observation::GateProbeFailure> {
    crate::window_observation::probe_window_gate(identity.hwnd(), identity, local_only_apps)
}

/// 首显专用写前探针，保留身份、隐私与权限门禁。
pub fn probe_first_show_identity_gate(
    identity: &WindowIdentity,
    local_only_apps: &[String],
) -> Result<crate::window_observation::GateProbe, crate::window_observation::GateProbeFailure> {
    crate::window_observation::probe_first_show_gate(identity, local_only_apps)
}

/// 发起首显放置前复核窗口仍可见、未拖动且位置未变。
pub fn first_show_position_safe(expected: &WindowSnapshot) -> bool {
    crate::window_observation::first_show_position_safe(expected)
}
