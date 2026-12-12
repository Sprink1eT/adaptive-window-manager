//! 目标激活：只把前台切到目标，不移动、不缩放，不发任何键盘输入。
//! 成功以 GetForegroundWindow 实测为准；被拒绝就如实返回，不假报成功。
use super::winid::to_hwnd;
use crate::logic::stack::Activation;
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, SetFocus, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow,
    GA_ROOT, SW_RESTORE,
};

/// 前台切换是异步生效的：轮询确认，最多等这么久。
const CONFIRM_BUDGET: Duration = Duration::from_millis(250);

fn foreground_root() -> isize {
    unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT).0 as isize }
}

/// 零位移鼠标事件：不移动光标、不产生键盘输入，但让系统把本进程算作“刚收到输入”，
/// 从而满足前台锁的放行条件。滚轮由 WebView2 的独立进程接收，本进程不算收到输入，需要这一步。
fn nudge_input() {
    let mouse = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: mouse } };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

fn confirmed(raw: isize) -> bool {
    let start = Instant::now();
    while start.elapsed() < CONFIRM_BUDGET {
        if foreground_root() == raw {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    foreground_root() == raw
}

/// 调用前必须已通过身份校验。返回 (结果, 实际前台句柄, 过程说明)，后两项给日志用，便于真机定位。
pub fn activate(raw: isize) -> (Activation, isize, String) {
    let hwnd = to_hwnd(raw);
    let t = Instant::now();
    let mut note = String::new();
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            note.push_str("先还原最小化;");
        }
        let first = SetForegroundWindow(hwnd).as_bool();
        let ok = first && confirmed(raw);
        note.push_str(&format!("首次SetForegroundWindow={first} 确认={ok} {}ms;", t.elapsed().as_millis()));
        if ok {
            return (Activation::Ok, raw, note);
        }
        // 兜底一：零位移鼠标事件换取前台权限，再试一次
        nudge_input();
        let nudged = SetForegroundWindow(hwnd).as_bool() && confirmed(raw);
        note.push_str(&format!("输入微推后确认={nudged} {}ms;", t.elapsed().as_millis()));
        if nudged {
            return (Activation::Ok, raw, note);
        }
        // 兜底二：前台锁拒绝时，把输入队列临时挂到当前前台线程再试一次（不产生键盘输入）
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let second = SetForegroundWindow(hwnd).as_bool();
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        note.push_str(&format!("兜底(附加输入队列={attached}) SetForegroundWindow={second};"));
    }
    let actual = foreground_root();
    if confirmed(raw) {
        (Activation::Ok, raw, note)
    } else {
        (Activation::Denied("系统未把前台交给目标".into()), actual, note)
    }
}
