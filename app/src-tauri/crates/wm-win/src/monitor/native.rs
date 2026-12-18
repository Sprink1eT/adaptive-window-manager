use super::{
    monitor_key_for_device, rect_from_work_area_edges, MonitorApi, MonitorError, MonitorInfo,
};
use crate::window_snapshot::{verify_window_identity, SnapshotError, WindowIdentity};
use std::ffi::c_void;
use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use wm_core::frame_geometry::Rect;

// `GetDpiForMonitor` 的 windows 绑定受未开启的 `Win32_Graphics_Shcore` feature
// 门控；照观察模块本地声明先例在此声明，不为单个调用改 Cargo。
#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(
        monitor: *mut c_void,
        dpi_type: u32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;
}

// `GetTickCount64` 同理本地声明（与观察模块同一先例）。
#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

/// `MDT_EFFECTIVE_DPI`：系统为该显示器实际使用的 DPI。
const MDT_EFFECTIVE_DPI: u32 = 0;

pub(super) struct Win32Monitor;

impl MonitorApi for Win32Monitor {
    fn is_pm_v2(&self) -> bool {
        unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        }
    }

    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn work_area(&self, hwnd: HWND) -> Result<Rect, MonitorError> {
        // 窗口跨多屏时以其所属（最近）显示器为准，与任务书指定的
        // MONITOR_DEFAULTTONEAREST 语义一致。
        let monitor = monitor_from_window(hwnd)?;
        Ok(monitor_info(monitor)?.work_area)
    }

    fn monitor_info(&self, hwnd: HWND) -> Result<MonitorInfo, MonitorError> {
        let monitor = monitor_from_window(hwnd)?;
        monitor_info(monitor)
    }
}

fn monitor_from_window(hwnd: HWND) -> Result<HMONITOR, MonitorError> {
    let monitor = unsafe {
        SetLastError(ERROR_SUCCESS);
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    };
    if monitor.0.is_null() {
        return Err(MonitorError::ApiFailure {
            api: "MonitorFromWindow",
            last_error: unsafe { GetLastError() }.0,
        });
    }
    Ok(monitor)
}

/// 同一主屏句柄读取真实工作区与有效 DPI，拒绝使用非 PMv2 坐标。
pub(super) fn primary_monitor_info() -> Result<MonitorInfo, MonitorError> {
    if !Win32Monitor.is_pm_v2() {
        return Err(MonitorError::DpiContext);
    }
    let monitor = unsafe {
        SetLastError(ERROR_SUCCESS);
        MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
    };
    if monitor.0.is_null() {
        return Err(MonitorError::ApiFailure {
            api: "MonitorFromPoint",
            last_error: unsafe { GetLastError() }.0,
        });
    }
    monitor_info(monitor)
}

/// 单调毫秒时钟公开入口（供上层候选期限与耗时口径与观察 tick 对齐）。
pub(super) fn monotonic_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// 由句柄取完整信息：设备名当场哈希为不透明键，原名绝不外传。
fn monitor_info(monitor: HMONITOR) -> Result<MonitorInfo, MonitorError> {
    // MONITORINFOEXW 才带 szDevice（设备名）；MONITORINFO 无此字段。
    let mut info = MONITORINFOEXW {
        monitorInfo: windows::Win32::Graphics::Gdi::MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        szDevice: [0; 32],
    };
    let ok = unsafe {
        SetLastError(ERROR_SUCCESS);
        GetMonitorInfoW(monitor, &mut info.monitorInfo)
    }
    .as_bool();
    if !ok {
        return Err(MonitorError::ApiFailure {
            api: "GetMonitorInfoW",
            last_error: unsafe { GetLastError() }.0,
        });
    }
    let device = wide_to_string(&info.szDevice);
    let work = info.monitorInfo.rcWork;
    Ok(MonitorInfo {
        monitor_key: monitor_key_for_device(&device),
        work_area: rect_from_work_area_edges([work.left, work.top, work.right, work.bottom])?,
        dpi: effective_dpi(monitor),
    })
}

/// 有效 DPI 只读查询；失败返回 `None`（上层按无法核实跳过，绝不猜测）。
fn effective_dpi(monitor: HMONITOR) -> Option<i32> {
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    let hr = unsafe {
        GetDpiForMonitor(
            monitor.0,
            MDT_EFFECTIVE_DPI,
            std::ptr::from_mut(&mut dpi_x),
            std::ptr::from_mut(&mut dpi_y),
        )
    };
    if hr == 0 && dpi_x > 0 && dpi_x == dpi_y {
        i32::try_from(dpi_x).ok()
    } else {
        None
    }
}

/// 枚举回调上下文：依次收集显示器句柄数值（指针宽整数，仅本调用内流转）。
struct MonitorCollector(Vec<usize>);

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _dc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> windows::Win32::Foundation::BOOL {
    let collector = unsafe { &mut *(data.0 as *mut MonitorCollector) };
    collector.0.push(monitor.0 as usize);
    windows::Win32::Foundation::BOOL(1)
}

/// 枚举全部在线显示器完整信息；非 PMv2 返回空表（坐标不可信）。
pub(super) fn enumerate_monitors() -> Vec<MonitorInfo> {
    let probe = Win32Monitor;
    if !<Win32Monitor as MonitorApi>::is_pm_v2(&probe) {
        return Vec::new();
    }
    let mut collector = MonitorCollector(Vec::new());
    let enumerated = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(std::ptr::from_mut(&mut collector) as isize),
        )
    }
    .as_bool();
    if !enumerated {
        return Vec::new();
    }
    collector
        .0
        .into_iter()
        .filter_map(|raw| monitor_info(HMONITOR(raw as *mut c_void)).ok())
        .collect()
}

/// `szDevice` 定长宽字符转字符串（以首个 NUL 结尾；解码失败按空串处理，
/// 哈希结果只作本机匹配键，空设备名之间同键由上层重复键判定兜底）。
fn wide_to_string(chars: &[u16]) -> String {
    let end = chars.iter().position(|c| *c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..end])
}
