//! 句柄 → 身份 / 类名 / 受保护判定 / 矩形。只读查询，不改任何窗口。
use crate::logic::anchor::TargetState;
use crate::logic::identity::Identity;
use std::ffi::c_void;
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetPropW, GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed,
};

/// 夹具受保护窗口的类名与窗口属性名。
pub const PROTECTED_CLASS: &str = "AWMFixtureProtected";
/// 额外的隐私名单（进程名，小写）：微信等，即使不在夹具里也跳过。
const PRIVATE_PROCESSES: [&str; 3] = ["wechat.exe", "weixin.exe", "wechatappex.exe"];

pub fn to_hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// 进程创建时间；打不开进程（权限/已退出）返回 None，调用方按“无法确认身份”处理。
fn process_created(pid: u32) -> Option<u64> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    let ok = unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) }.is_ok();
    let _ = unsafe { CloseHandle(h) };
    ok.then(|| ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64)
}

pub fn process_name(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
    let _ = unsafe { CloseHandle(h) };
    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().unwrap_or("").to_lowercase())
}

/// 此刻按句柄查身份；窗口不存在或无法确认进程时返回 None。
pub fn identity_of(raw: isize) -> Option<Identity> {
    let hwnd = to_hwnd(raw);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    Some(Identity { hwnd: raw, pid, created: process_created(pid)? })
}

/// 受保护：夹具类名、AWM_PROTECTED 窗口属性，或隐私进程名单。三者任一成立即不预览、不读 UIA。
pub fn is_protected(raw: isize) -> bool {
    let hwnd = to_hwnd(raw);
    if class_name(hwnd) == PROTECTED_CLASS {
        return true;
    }
    if !unsafe { GetPropW(hwnd, w!("AWM_PROTECTED")) }.is_invalid() {
        return true;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    process_name(pid).is_some_and(|n| PRIVATE_PROCESSES.contains(&n.as_str()))
}

/// 可见边框矩形（物理像素），日志用。
pub fn frame_rect(raw: isize) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            to_hwnd(raw),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(r)
}

/// 目标窗口状态（只读）：不存在→Unavailable；最小化/最大化用 IsIconic/IsZoomed；
/// 全屏判据是可见边框恰好等于所在显示器的整屏矩形（rcMonitor 而不是工作区）。
pub fn window_state(raw: isize) -> TargetState {
    let hwnd = to_hwnd(raw);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return TargetState::Unavailable;
        }
        if IsIconic(hwnd).as_bool() {
            return TargetState::Minimized;
        }
        if IsZoomed(hwnd).as_bool() {
            return TargetState::Maximized;
        }
        let Some(frame) = frame_rect(raw) else { return TargetState::Unavailable };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            let m = info.rcMonitor;
            if frame.left == m.left && frame.top == m.top && frame.right == m.right && frame.bottom == m.bottom {
                return TargetState::Fullscreen;
            }
        }
    }
    TargetState::Normal
}

pub fn fmt_rect(r: &RECT) -> String {
    format!("[{},{},{},{}]", r.left, r.top, r.right, r.bottom)
}
