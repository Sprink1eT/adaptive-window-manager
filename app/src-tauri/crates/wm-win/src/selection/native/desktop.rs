use super::Error;
use crate::hotkey::HotkeyBackend;
use crate::selection::SelectionBackend;
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub(super) struct Owned(pub(super) Option<HWND>);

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
