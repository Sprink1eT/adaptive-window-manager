//! 只响应一次明确的用户唤起。慢启动、切走或系统拒绝时不再追焦。
use std::time::Duration;

fn current(before: usize, now: usize, age: Duration) -> bool {
    before != 0 && before == now && age < Duration::from_secs(2)
}

#[cfg(windows)]
pub struct PageActivation {
    foreground: usize,
    at: std::time::Instant,
}

#[cfg(windows)]
impl PageActivation {
    pub fn capture() -> Self {
        Self {
            foreground: super::target::foreground(),
            at: std::time::Instant::now(),
        }
    }

    pub fn is_current(&self) -> bool {
        current(
            self.foreground,
            super::target::foreground(),
            self.at.elapsed(),
        )
    }

    /// 只在 Tauri 主线程对该线程自己的管理窗发出普通请求。
    /// Tao 0.38 的 set_focus 在系统拒绝后会合成按键，不能用于此处。
    pub fn request(self, raw: usize) {
        use windows::Win32::{
            Foundation::HWND,
            System::Threading::GetCurrentThreadId,
            UI::WindowsAndMessaging::{
                GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
            },
        };
        let hwnd = HWND(raw as _);
        unsafe {
            if raw != self.foreground
                && GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId()
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && self.is_current()
            {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

#[test]
fn only_a_fresh_unchanged_foreground_can_be_activated() {
    assert!(current(1, 1, Duration::from_millis(250)));
    assert!(!current(1, 2, Duration::from_millis(250)));
    assert!(!current(1, 0, Duration::ZERO));
    assert!(!current(0, 0, Duration::ZERO));
    assert!(!current(1, 1, Duration::from_secs(2)));
}
