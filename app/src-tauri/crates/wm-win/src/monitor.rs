//! 窗口所在显示器的物理工作区矩形（`rcWork`）只读查询。
//!
//! 物理像素语义依赖 PMv2：线程不是每显示器 V2 感知就直接拒绝，
//! 不拿缩放坐标冒充真实工作区。查询前后各复核一次身份，
//! 避免窗口在两次系统调用之间被换掉时返回别窗的工作区。

mod native;
#[cfg(test)]
mod tests;

use native::Win32Monitor;
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;

use crate::window_snapshot::{SnapshotError, WindowIdentity};

/// 工作区查询失败结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorError {
    /// 当前线程不是 PMv2，坐标不可信。
    DpiContext,
    WindowGone,
    IdentityMismatch,
    Snapshot(SnapshotError),
    ApiFailure {
        api: &'static str,
        last_error: u32,
    },
    /// `rcWork` 不是正宽高或换算 `Rect` 会溢出 `i32`。
    InvalidWorkArea,
}

impl MonitorError {
    /// 稳定码（`^[a-z0-9_]{1,48}$`），供日志与上层透传。
    pub fn reason_code(&self) -> &'static str {
        match self {
            MonitorError::DpiContext => "dpi_context",
            MonitorError::WindowGone => "window_gone",
            MonitorError::IdentityMismatch => "identity_mismatch",
            MonitorError::Snapshot(error) => crate::window_write::snapshot_code(error),
            MonitorError::ApiFailure { .. } => "api_failure",
            MonitorError::InvalidWorkArea => "invalid_work_area",
        }
    }
}

/// 查询需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait MonitorApi {
    fn is_pm_v2(&self) -> bool;
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError>;
    fn work_area(&self, hwnd: HWND) -> Result<Rect, MonitorError>;
}

/// 查 `hwnd` 所在显示器的工作区物理矩形；
/// 调用方须已用 75 快照核实身份，本函数前后还会各复核一次。
pub fn window_work_area(hwnd: HWND, identity: &WindowIdentity) -> Result<Rect, MonitorError> {
    window_work_area_with(&Win32Monitor, hwnd, identity)
}

fn window_work_area_with(
    api: &impl MonitorApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<Rect, MonitorError> {
    if !api.is_pm_v2() {
        return Err(MonitorError::DpiContext);
    }
    api.verify_identity(hwnd, identity)
        .map_err(map_snapshot_error)?;
    let area = api.work_area(hwnd)?;
    api.verify_identity(hwnd, identity)
        .map_err(map_snapshot_error)?;
    Ok(area)
}

fn map_snapshot_error(error: SnapshotError) -> MonitorError {
    match error {
        SnapshotError::WindowGone => MonitorError::WindowGone,
        SnapshotError::IdentityMismatch => MonitorError::IdentityMismatch,
        other => MonitorError::Snapshot(other),
    }
}

/// 把 `rcWork` 的四边换成 `Rect` 并做正宽高/溢出校验。
/// 宽高用 `i64` 差值再收窄回 `i32`，极端端点相减溢出时判无效工作区。
fn rect_from_work_area_edges([left, top, right, bottom]: [i32; 4]) -> Result<Rect, MonitorError> {
    if right <= left || bottom <= top {
        return Err(MonitorError::InvalidWorkArea);
    }
    let width = i64::from(right) - i64::from(left);
    let height = i64::from(bottom) - i64::from(top);
    let width = i32::try_from(width).map_err(|_| MonitorError::InvalidWorkArea)?;
    let height = i32::try_from(height).map_err(|_| MonitorError::InvalidWorkArea)?;
    Ok(Rect {
        x: left,
        y: top,
        width,
        height,
    })
}
