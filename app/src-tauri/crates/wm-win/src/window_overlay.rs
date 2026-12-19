//! 不激活浮层窗的原生显示/隐藏（#170 M3a 提示窗托管）：
//! 显示前先给窗口加上 WS_EX_NOACTIVATE，再以
//! `SetWindowPos(SWP_NOACTIVATE | SWP_SHOWWINDOW)` 显示到目标矩形，
//! 全程不请求前台、不夺输入焦点；隐藏同样走不激活的 SetWindowPos。
//! 句柄由调用方（Tauri 窗口层）传入，本模块只做样式与显隐，不建窗。

use windows::Win32::Foundation::{GetLastError, HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
    SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
};
use wm_core::frame_geometry::Rect;

/// 只在用户请求打开主窗后核对结果，避免把派发成功等同于实际取得前台。
pub fn is_visible_foreground_window(hwnd_raw: isize) -> bool {
    let hwnd = hwnd_from_raw(hwnd_raw);
    !hwnd.0.is_null()
        && unsafe {
            IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetForegroundWindow() == hwnd
        }
}

/// WS_EX_NOACTIVATE：窗口永不因点击/显示而成为活跃窗（浮层防抢焦点的根）。
const WS_EX_NOACTIVATE_VALUE: u32 = 0x0800_0000;

/// 调用方签名里的 HWND 可能是另一 windows crate 版本的类型（Tauri 与本
/// crate 版本不同），故入参统一收原始指针值，内部再转本 crate 的 HWND。
fn hwnd_from_raw(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

/// 给窗口叠加 WS_EX_NOACTIVATE 样式位（幂等）；失败回 Win32 错误码供日志归类。
pub fn mark_window_no_activate(hwnd_raw: isize) -> Result<(), u32> {
    let hwnd = hwnd_from_raw(hwnd_raw);
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let wanted = (current as u32) | WS_EX_NOACTIVATE_VALUE;
    if wanted == current as u32 {
        return Ok(());
    }
    let _previous = unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted as isize) };
    let last_error = unsafe { GetLastError() }.0;
    let applied = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    if (applied as u32) & WS_EX_NOACTIVATE_VALUE != 0 {
        Ok(())
    } else {
        Err(last_error)
    }
}

/// 不激活显示到目标矩形并保持置顶：先标记 NOACTIVATE，
/// 再 SetWindowPos(TOPMOST, rect, SWP_NOACTIVATE | SWP_SHOWWINDOW)。
pub fn show_window_no_activate(hwnd_raw: isize, rect: Rect) -> Result<(), u32> {
    mark_window_no_activate(hwnd_raw)?;
    let hwnd = hwnd_from_raw(hwnd_raw);
    let result = unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    result.map_err(|_| unsafe { GetLastError() }.0)
}

/// 不激活隐藏（SW_HIDE 语义走 SetWindowPos 的 SWP_HIDEWINDOW）：
/// 不动位置与 Z 序，绝不激活其他窗口之外的任何窗。
pub fn hide_window_no_activate(hwnd_raw: isize) -> Result<(), u32> {
    let hwnd = hwnd_from_raw(hwnd_raw);
    let result = unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )
    };
    result.map_err(|_| unsafe { GetLastError() }.0)
}

/// 由宿主先确认身份，只读自有无边框提示窗的物理矩形。
pub fn overlay_rect(hwnd_raw: isize) -> Result<Rect, u32> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd_from_raw(hwnd_raw), &mut rect) }
        .map_err(|_| unsafe { GetLastError() }.0)?;
    Ok(Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

/// 原子移动及缩放，不改顶层顺序、可见状态或激活状态。
pub fn position_overlay_no_activate(hwnd_raw: isize, rect: Rect) -> Result<(), u32> {
    unsafe {
        SetWindowPos(
            hwnd_from_raw(hwnd_raw),
            HWND::default(),
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    }
    .map_err(|_| unsafe { GetLastError() }.0)
}

pub fn overlay_visible(hwnd_raw: isize) -> bool {
    unsafe { IsWindowVisible(hwnd_from_raw(hwnd_raw)).as_bool() }
}
