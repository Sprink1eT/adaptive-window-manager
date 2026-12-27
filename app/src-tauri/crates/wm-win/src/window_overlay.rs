//! 不激活浮层窗的原生显示/隐藏（#170 M3a 提示窗托管）：
//! 显示前先给窗口加上 WS_EX_NOACTIVATE，再以
//! `SetWindowPos(SWP_NOACTIVATE | SWP_SHOWWINDOW)` 显示到目标矩形，
//! 全程不请求前台、不夺输入焦点；隐藏同样走不激活的 SetWindowPos。
//! 句柄由调用方（Tauri 窗口层）传入，本模块只做样式与显隐，不建窗。

use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, SetWindowLongPtrW,
    SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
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
    mark_style(
        || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) },
        |style| unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style) },
    )
}

// 读写都可能合法返回零，每次独立清错。读取失败时不能按空样式覆盖原有位。
fn style_call(call: impl FnOnce() -> isize) -> Result<u32, u32> {
    unsafe { SetLastError(ERROR_SUCCESS) };
    let value = call();
    if value == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_SUCCESS {
            return Err(error.0);
        }
    }
    Ok(value as u32)
}

fn mark_style(read: impl Fn() -> isize, write: impl FnOnce(isize) -> isize) -> Result<(), u32> {
    let current = style_call(&read)?;
    let wanted = current | WS_EX_NOACTIVATE_VALUE;
    if wanted == current {
        return Ok(());
    }
    style_call(|| write(wanted as isize))?;
    if style_call(read)? & WS_EX_NOACTIVATE_VALUE != 0 {
        Ok(())
    } else {
        Err(0) // 调用本身成功但回读不符，没有可归因的系统错误码。
    }
}

/// 不激活显示到目标矩形并保持置顶：先标记 NOACTIVATE，
/// 再 SetWindowPos(TOPMOST, rect, SWP_NOACTIVATE | SWP_SHOWWINDOW)。
pub fn show_window_no_activate(hwnd_raw: isize, rect: Rect) -> Result<(), u32> {
    mark_window_no_activate(hwnd_raw)?;
    let hwnd = hwnd_from_raw(hwnd_raw);
    let result = unsafe {
        SetLastError(ERROR_SUCCESS);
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
    result.map_err(crate::win32_error_code)
}

/// 不激活隐藏（SW_HIDE 语义走 SetWindowPos 的 SWP_HIDEWINDOW）：
/// 不动位置与 Z 序，绝不激活其他窗口之外的任何窗。
pub fn hide_window_no_activate(hwnd_raw: isize) -> Result<(), u32> {
    let hwnd = hwnd_from_raw(hwnd_raw);
    let result = unsafe {
        SetLastError(ERROR_SUCCESS);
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
    result.map_err(crate::win32_error_code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

    fn failed() -> isize {
        unsafe { SetLastError(ERROR_ACCESS_DENIED) };
        0
    }

    #[test]
    fn failed_style_read_never_writes_and_write_failure_is_final() {
        assert_eq!(mark_style(failed, |_| panic!("不可写入")), Err(5));
        let reads = Cell::new(0);
        assert_eq!(
            mark_style(|| reads.replace(reads.get() + 1), |_| failed()),
            Err(5)
        );
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn zero_style_ignores_old_errors_but_readback_must_confirm_the_bit() {
        for old in [0, 0x80] {
            let style = Cell::new(old);
            unsafe { SetLastError(ERROR_ACCESS_DENIED) };
            assert_eq!(mark_style(|| style.get(), |s| style.replace(s)), Ok(()));
            assert_eq!(style.get() as u32, old as u32 | WS_EX_NOACTIVATE_VALUE);
            assert_eq!(mark_style(|| style.get(), |_| panic!("不可重写")), Ok(()));
        }
        assert_eq!(mark_style(|| 0, |_| 0), Err(0));
    }
}
