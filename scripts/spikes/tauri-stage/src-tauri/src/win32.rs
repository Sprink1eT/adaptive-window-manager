//! 前台窗口排布与撤销栈。所有坐标都是物理像素；可见边框以 DWMWA_EXTENDED_FRAME_BOUNDS 为准。

use crate::config::log;
use std::ffi::c_void;
use std::sync::Mutex;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// 排除的系统窗口类名：桌面与任务栏。
const EXCLUDED_CLASSES: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

#[derive(Clone, Copy)]
struct UndoEntry {
    hwnd: isize,
    rect: RECT,
    show_cmd: u32,
}

static UNDO: Mutex<Vec<UndoEntry>> = Mutex::new(Vec::new());

/// 排布成功后给舞台层用的信息：目标矩形与所在显示器（物理像素，屏幕坐标）。
pub struct Arranged {
    pub target: RECT,
    pub monitor: RECT,
}

fn fmt(r: &RECT) -> String {
    format!("[{},{},{},{}]", r.left, r.top, r.right, r.bottom)
}

fn process_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return format!("pid{pid}");
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    };
    let _ = unsafe { CloseHandle(h) };
    match ok {
        Ok(()) => String::from_utf16_lossy(&buf[..len as usize])
            .rsplit('\\')
            .next()
            .unwrap_or("?")
            .to_string(),
        Err(_) => format!("pid{pid}"),
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// 返回不能动的原因；None 表示可以排布。
fn skip_reason(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return Some("没有前台窗口".into());
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == std::process::id() {
        return Some("自己的窗口".into());
    }
    let class = class_name(hwnd);
    if EXCLUDED_CLASSES.contains(&class.as_str()) {
        return Some(format!("系统窗口 {class}"));
    }
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return Some("已最小化".into());
    }
    None
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

fn frame_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if ok.is_err() {
        return window_rect(hwnd);
    }
    r
}

/// 返回 (显示器全区, 工作区)。
fn monitor_areas(hwnd: HWND) -> (RECT, RECT) {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    (info.rcMonitor, info.rcWork)
}

/// 目标可见矩形 → SetWindowPos 要用的窗口矩形：加回隐形阴影边（窗口矩形与可见边框之差）。
fn compensate(visible: RECT, win: RECT, frame: RECT) -> RECT {
    RECT {
        left: visible.left - (frame.left - win.left),
        top: visible.top - (frame.top - win.top),
        right: visible.right + (win.right - frame.right),
        bottom: visible.bottom + (win.bottom - frame.bottom),
    }
}

fn place(hwnd: HWND, r: RECT) -> windows::core::Result<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
}

/// 前台窗口 → 所在显示器工作区左 1/3。先压撤销栈，再 SetWindowPos（只调一次）。
/// 最大化窗口要先还原，否则系统会忽略目标矩形；这一步是 ShowWindow，不是 SetWindowPos。
pub fn arrange_left_third() -> Option<Arranged> {
    let hwnd = unsafe { GetForegroundWindow() };
    if let Some(why) = skip_reason(hwnd) {
        log(&format!("排布 hwnd={:#x} 结果=跳过 原因={why}", hwnd.0 as isize));
        return None;
    }
    let name = process_name(hwnd);
    let orig = window_rect(hwnd);
    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let _ = unsafe { GetWindowPlacement(hwnd, &mut wp) };
    UNDO.lock().unwrap().push(UndoEntry { hwnd: hwnd.0 as isize, rect: orig, show_cmd: wp.showCmd });
    if wp.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }
    let (monitor, work) = monitor_areas(hwnd);
    let visible = RECT {
        left: work.left,
        top: work.top,
        right: work.left + (work.right - work.left) / 3,
        bottom: work.bottom,
    };
    let target = compensate(visible, window_rect(hwnd), frame_rect(hwnd));
    let result = place(hwnd, target);
    let after = frame_rect(hwnd);
    let verdict = match &result {
        Ok(()) => "成功".to_string(),
        Err(e) => format!("失败 原因={e}"),
    };
    log(&format!(
        "排布 hwnd={:#x} 进程={name} 原矩形={} 目标矩形={} 落位后可见={} 结果={verdict}",
        hwnd.0 as isize,
        fmt(&orig),
        fmt(&visible),
        fmt(&after)
    ));
    result.ok().map(|()| Arranged { target: visible, monitor })
}

/// 撤销：还原上一次的矩形和 showCmd。窗口已不存在则记一行“跳过”。
pub fn undo() {
    let Some(e) = UNDO.lock().unwrap().pop() else {
        log("撤销 结果=跳过 原因=撤销栈为空");
        return;
    };
    let hwnd = HWND(e.hwnd as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        log(&format!("撤销 hwnd={:#x} 结果=跳过 原因=窗口已不存在", e.hwnd));
        return;
    }
    let result = if e.show_cmd == SW_SHOWMAXIMIZED.0 as u32 {
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWMAXIMIZED) };
        Ok(())
    } else {
        place(hwnd, e.rect)
    };
    log(&format!(
        "撤销 hwnd={:#x} 目标矩形={} showCmd={} 结果={}",
        e.hwnd,
        fmt(&e.rect),
        e.show_cmd,
        result.map_or_else(|e| format!("失败 原因={e}"), |()| "成功".into())
    ));
}
