use super::Error;
use crate::hotkey::HotkeyBackend;
use crate::selection::SelectionBackend;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub(super) struct Owned(Option<HWND>);

impl Owned {
    pub fn live(&self) -> Option<HWND> {
        self.0
            .filter(|&hwnd| unsafe { GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId() })
    }

    pub fn close(&mut self) -> bool {
        if self.0.is_none() {
            return true;
        }
        if let Some(hwnd) = self.live() {
            if unsafe { DestroyWindow(hwnd) }.is_ok() {
                self.0 = None;
                return true;
            }
        }
        false
    }

    pub fn show(&mut self, text: &str) -> bool {
        let before = unsafe { GetForegroundWindow() };
        if self.0.is_none() {
            // STATIC 的 SS_CENTER | SS_CENTERIMAGE。无需自绘、激活或焦点控件。
            let width = 300;
            let left = (unsafe { GetSystemMetrics(SM_CXSCREEN) } - width) / 2;
            self.0 = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("STATIC"),
                    None,
                    WS_POPUP | WS_BORDER | WINDOW_STYLE(0x201),
                    left,
                    24,
                    width,
                    48,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .ok();
        }
        let Some(hwnd) = self.live() else {
            return false;
        };
        unsafe {
            SetWindowTextW(hwnd, &HSTRING::from(text)).is_ok()
                && SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOMOVE,
                )
                .is_ok()
                && UpdateWindow(hwnd).as_bool()
                && GetForegroundWindow() == before
                && self.visible()
        }
    }

    pub fn visible(&self) -> bool {
        let Some(hwnd) = self.live() else {
            return false;
        };
        let mut r = RECT::default();
        let mut cloak = 0u32;
        let required = WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        unsafe {
            let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
            if !style.contains(required)
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || GetForegroundWindow() == hwnd
                || GetWindowRect(hwnd, &mut r).is_err()
                || r.right - r.left < 300
                || r.bottom - r.top < 48
                || DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    std::ptr::from_mut(&mut cloak).cast(),
                    4,
                )
                .is_err()
                || cloak != 0
            {
                return false;
            }
            // 只核实提示自身的命中范围，不读遮挡者信息。WindowFromPoint 会跳过静态文字。
            let mid = (r.left + r.right) / 2;
            [mid - 60, mid, mid + 60].into_iter().all(|x| {
                let point = POINT {
                    x,
                    y: (r.top + r.bottom) / 2,
                };
                ChildWindowFromPointEx(GetDesktopWindow(), point, CWP_SKIPINVISIBLE) == hwnd
            })
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) struct Receiver {
    pub window: Owned,
    failed: Vec<i32>,
}

impl Receiver {
    pub fn create() -> Result<Self, Error> {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                None,
                None,
            )
        }
        .map_err(|_| Error::Receiver)?;
        Ok(Self {
            window: Owned(Some(hwnd)),
            failed: vec![],
        })
    }

    pub fn close(&mut self) -> bool {
        if let Some(hwnd) = self.window.live() {
            self.failed
                .retain(|&id| unsafe { UnregisterHotKey(hwnd, id) }.is_err());
        }
        // 销毁专用接收者后绝不拿旧句柄重试。注销未获确认即使毁窗成功也上报失败。
        self.window.close() && self.failed.is_empty()
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.close();
    }
}

impl HotkeyBackend for &mut Receiver {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        let hwnd = self.window.live().ok_or(1400u32)?;
        unsafe {
            SetLastError(ERROR_SUCCESS);
            RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(modifiers), vk).map_err(|_| GetLastError().0)
        }
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        let hwnd = self.window.live().ok_or(1400u32)?;
        unsafe {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(hwnd, id).map_err(|_| GetLastError().0)
        }
    }
}

impl SelectionBackend for &mut Receiver {
    fn retire_receiver(&mut self, failed_ids: Vec<i32>) -> bool {
        self.failed = failed_ids;
        self.close()
    }
}
