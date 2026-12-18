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

/// 一台在线显示器的只读快照：不透明键 + 当前工作区 + 当前 DPI。
///
/// `monitor_key` 由设备名单向哈希生成（不含原始设备名），供缓存记录
/// 精确匹配、拔屏后判定离线；`dpi=None` 表示无法核实，上层按跳过处理。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub monitor_key: String,
    pub work_area: Rect,
    pub dpi: Option<i32>,
}

/// 由显示器设备名生成稳定不透明键：`mon_` 加 16 位小写十六进制。
/// 同设备重启后一致、不同设备相异（64 位 FNV-1a + splitmix64 收尾，
/// 非密码学承诺，仅作本机匹配键）；原始设备名绝不外传或落库。
pub fn monitor_key_for_device(device_name: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in device_name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut mixed = hash ^ (device_name.len() as u64).rotate_left(32);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    format!("mon_{mixed:016x}")
}

/// 枚举当前全部在线显示器；非 PMv2 返回空表（坐标不可信，整体失败关闭）。
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    native::enumerate_monitors()
}

/// 查询当前主屏物理工作区和有效 DPI。DPI 查询失败保留为 `None`。
pub fn primary_monitor_info() -> Result<MonitorInfo, MonitorError> {
    native::primary_monitor_info()
}

/// 单调毫秒时钟（与 `GetTickCount64` 同源，供候选期限与耗时统计）。
pub fn monotonic_ms() -> u64 {
    native::monotonic_ms()
}

/// 查询需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait MonitorApi {
    fn is_pm_v2(&self) -> bool;
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError>;
    fn work_area(&self, hwnd: HWND) -> Result<Rect, MonitorError>;
    fn monitor_info(&self, hwnd: HWND) -> Result<MonitorInfo, MonitorError>;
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

/// 查窗口所属显示器的完整信息（键 + 工作区 + DPI），前后复核身份。
pub fn window_monitor_info(
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<MonitorInfo, MonitorError> {
    window_monitor_info_with(&Win32Monitor, hwnd, identity)
}

fn window_monitor_info_with(
    api: &impl MonitorApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<MonitorInfo, MonitorError> {
    if !api.is_pm_v2() {
        return Err(MonitorError::DpiContext);
    }
    api.verify_identity(hwnd, identity)
        .map_err(map_snapshot_error)?;
    let info = api.monitor_info(hwnd)?;
    api.verify_identity(hwnd, identity)
        .map_err(map_snapshot_error)?;
    Ok(info)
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
