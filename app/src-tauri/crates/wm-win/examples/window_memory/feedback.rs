//! 只回应用户的显式操作。只绘制本程序的短句，不取外部窗口标题，不拦截点击。
use std::cell::{Cell, RefCell};
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
};
use wm_core::frame_geometry::Rect;
use wm_win::window_overlay::show_window_no_activate;

thread_local! {
    static LAST:Cell<HWND>=const{Cell::new(HWND(std::ptr::null_mut()))};
    static LINE:RefCell<Vec<u16>>=const{RefCell::new(Vec::new())};
}

pub unsafe fn show(origin: HWND, message: &str) -> Option<HWND> {
    let previous = LAST.take();
    if !previous.0.is_null() {
        let _ = DestroyWindow(previous);
    }
    let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
    let class = w!("AdaptiveWM.ManualFeedback");
    let _ = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class,
        ..Default::default()
    });
    let front = GetForegroundWindow();
    // 写后回读期间用户可能已切窗。此时只在屏幕上缘说明归属，不把旧尺寸贴在新窗口旁。
    let switched = !origin.0.is_null() && front != origin;
    let message = if switched {
        "上一窗口的操作结果已更新，请查看适窗面板"
    } else {
        message
    };
    let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    let area = info.rcWork;
    let mut frame = RECT::default();
    if switched || GetWindowRect(front, &mut frame).is_err() {
        frame = area;
    }
    let dpi = GetDpiForWindow(front).max(96) as i32;
    let px = |n: i32| n * dpi / 96;
    let line = format!("适窗   ·   {message}");
    let units: i32 = line
        .chars()
        .map(|c| if c.is_ascii() { 9 } else { 15 })
        .sum();
    let width = px(units + 30).min(area.right - area.left);
    let height = px(36);
    if width <= 0 || height > area.bottom - area.top {
        return None;
    }
    let x =
        (frame.left + (frame.right - frame.left - width) / 2).clamp(area.left, area.right - width);
    let above = frame.top - height - px(5);
    let y = if above >= area.top {
        above
    } else {
        frame.top + px(8)
    }
    .clamp(area.top, area.bottom - height);
    LINE.replace(line.encode_utf16().collect());
    // 与面板没有所有权关系。收起或最小化面板时仍可显示，任务切换中不生成条目。
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        class,
        None,
        WS_POPUP,
        x,
        y,
        width,
        height,
        None,
        None,
        instance,
        None,
    )
    .ok()?;
    LAST.set(hwnd);
    let clip = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(14), px(14));
    if SetWindowRgn(hwnd, clip, false) == 0 {
        let _ = DeleteObject(clip);
    }
    if SetLayeredWindowAttributes(hwnd, COLORREF(0), 244, LWA_ALPHA).is_err()
        || SetTimer(hwnd, 1, 3200, None) == 0
        || show_window_no_activate(
            hwnd.0 as isize,
            Rect {
                x,
                y,
                width,
                height,
            },
        )
        .is_err()
    {
        let _ = DestroyWindow(hwnd);
        return None;
    }
    Some(hwnd)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut box_ = RECT::default();
            let _ = GetClientRect(hwnd, &mut box_);
            // 与界面墨底按钮使用同一色值。
            let brush = CreateSolidBrush(COLORREF(0x00191b1c));
            FillRect(dc, &box_, brush);
            let _ = DeleteObject(brush);
            let font = CreateFontW(
                -((box_.bottom * 14) / 36),
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                DEFAULT_CHARSET.0.into(),
                0,
                0,
                CLEARTYPE_QUALITY.0.into(),
                0,
                w!("Microsoft YaHei UI"),
            );
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00ffffff));
            LINE.with_borrow_mut(|line| {
                DrawTextW(
                    dc,
                    line,
                    &mut box_,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            });
            SelectObject(dc, old);
            let _ = DeleteObject(font);
            let _ = EndPaint(hwnd, &paint);
        }
        WM_TIMER => {
            let _ = DestroyWindow(hwnd);
        }
        WM_NCDESTROY => {
            if LAST.get() == hwnd {
                LAST.set(HWND::default());
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}
