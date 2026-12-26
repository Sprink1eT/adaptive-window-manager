//! 手动确认后只取一次前台目标，同一短采样内复核，不枚举窗口。
use super::comparison::{compare, Comparison, Sample};
use std::{thread::sleep, time::Duration};
use windows::core::{w, HSTRING};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
    UI::WindowsAndMessaging::*,
};
use wm_win::{
    elevation::ElevationCheck,
    ensure_and_verify_pm_v2,
    process_privacy::{
        evaluate_privacy_check, query_window_process_name, PrivacyCheckVerdict, ProcessNameQuery,
    },
    window_actions::{
        check_snapshot_elevation, snapshot_has_trusted_dwm_frame, snapshot_monitor_info,
    },
    window_snapshot::{read_window_snapshot, WindowFrame, WindowIdentity, WindowState},
};

const CHANGED: &str = "窗口或屏幕发生了变化。请等窗口停稳后再试。";
const UNSUPPORTED: &str =
    "请选择普通、未最大化的文件资源管理器窗口。独立进程的文件夹窗口暂不支持。";
const UNVERIFIED: &str = "无法确认窗口身份、可见边框或屏幕缩放，已跳过预览。";

pub fn explain(reason: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(reason), w!("适窗 · 未生成预览"), MB_OK);
    }
}

pub fn run() -> Result<(), &'static str> {
    if !ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        return Err(UNVERIFIED);
    }
    let confirmed = unsafe {
        MessageBoxW(None,
            w!("点“确定”后，请在 5 秒内切到想预览的文件资源管理器。请选择未最大化的窗口，保持静止。\n\n只在本机核对前台窗口身份、边框和屏幕信息。不读标题或文件内容，不截图、不保存，也不会移动窗口。"),
            w!("适窗 · 单窗只读预览"), MB_OKCANCEL | MB_ICONINFORMATION)
    };
    if confirmed != IDOK {
        return Ok(());
    }
    sleep(Duration::from_secs(5));
    let preview = capture()?;
    super::view::show(preview).map_err(|_| "无法打开预览，原窗口未改变。")
}

fn capture() -> Result<Comparison, &'static str> {
    let hwnd = unsafe { GetForegroundWindow() };
    let (id, screen, first) = sample(hwnd)?;
    sleep(Duration::from_millis(160));
    let (again, monitor, last) = sample(hwnd)?;
    if id != again || screen != monitor || unsafe { GetForegroundWindow() } != hwnd {
        return Err(CHANGED);
    }
    compare(first, last).ok_or(CHANGED)
}

fn sample(hwnd: HWND) -> Result<(WindowIdentity, String, Sample), &'static str> {
    if hwnd.0.is_null() || unsafe { GetForegroundWindow() } != hwnd {
        return Err(CHANGED);
    }
    // 类名只限定体验对象。再与系统外壳进程核对，拒绝同名程序及桌面本身。
    let mut class = [0u16; 64];
    let mut pid = 0;
    let mut shell_pid = 0;
    let tid = unsafe {
        let len = GetClassNameW(hwnd, &mut class);
        let shell = GetShellWindow();
        if len <= 0
            || class[..len as usize] != *w!("CabinetWClass").as_wide()
            || shell.0.is_null()
            || GetWindowThreadProcessId(shell, Some(&mut shell_pid)) == 0
            || !IsWindowVisible(hwnd).as_bool()
            || GetAncestor(hwnd, GA_ROOTOWNER) != hwnd
        {
            return Err(UNSUPPORTED);
        }
        GetWindowThreadProcessId(hwnd, Some(&mut pid))
    };
    if tid == 0 || pid == 0 || pid != shell_pid {
        return Err(UNSUPPORTED);
    }
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let mut cloaked = 0u32;
    unsafe {
        GetGUIThreadInfo(tid, &mut gui).map_err(|_| UNVERIFIED)?;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .map_err(|_| UNVERIFIED)?;
    }
    if gui.hwndActive != hwnd || gui.flags.contains(GUI_INMOVESIZE) || cloaked != 0 {
        return Err(CHANGED);
    }

    let snap = read_window_snapshot(hwnd).map_err(|_| UNVERIFIED)?;
    let WindowFrame::Current(frame) = snap.frame else {
        return Err(UNSUPPORTED);
    };
    if snap.state != WindowState::Normal {
        return Err(UNSUPPORTED);
    }
    // 预览程序不打开托盘数据库。使用内置隐私名单，且只允许上面核对过的系统外壳。
    let process = query_window_process_name(hwnd, &snap.identity);
    if !matches!(&process, ProcessNameQuery::Resolved { executable_name } if executable_name == "explorer.exe")
        || !snapshot_has_trusted_dwm_frame(&snap)
        || evaluate_privacy_check(&process, &[]) != PrivacyCheckVerdict::Allowed
        || check_snapshot_elevation(&snap) != ElevationCheck::Writable
    {
        return Err(UNVERIFIED);
    }
    let info = snapshot_monitor_info(&snap).map_err(|_| UNVERIFIED)?;
    let dpi = info
        .dpi
        .and_then(|d| u32::try_from(d).ok())
        .ok_or(UNVERIFIED)?;
    let area = info.work_area;
    let frame = frame.visible;
    // 跨屏可见的部分不能直接当作丢失。多屏且不完全位于同一工作区时保守跳过。
    if (frame.x < area.x
        || frame.y < area.y
        || frame.x + frame.width > area.x + area.width
        || frame.y + frame.height > area.y + area.height)
        && unsafe { GetSystemMetrics(SM_CMONITORS) } != 1
    {
        return Err("多屏下请选完整位于一块屏幕工作区内的窗口。");
    }
    Ok((snap.identity, info.monitor_key, Sample { area, frame, dpi }))
}
