use super::Error;
use crate::hotkey::HotkeyBackend;
use crate::selection::SelectionBackend;
use windows::core::w;
use windows::Win32::Foundation::{SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub(super) struct Owned(Option<HWND>, usize);
const GENERATION: windows::core::PCWSTR = w!("AdaptiveWM.Selection.Owner");

fn same_owner(thread: u32, current: u32, expected: usize, actual: usize) -> bool {
    thread == current && current != 0 && expected != 0 && actual == expected
}

impl Owned {
    /// 仅在创建后立即绑定。销毁后即使同线程同句柄也不会继承原代次。
    pub fn bind(hwnd: HWND) -> Result<Self, Error> {
        use windows::Win32::Foundation::HANDLE;
        static NEXT: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
        let mark = NEXT.lock().ok().and_then(|mut n| {
            *n = n.checked_add(1)?;
            Some(*n)
        });
        if let Some(mark) = mark {
            if unsafe { SetPropW(hwnd, GENERATION, HANDLE(mark as _)) }.is_ok() {
                return Ok(Self(Some(hwnd), mark));
            }
        }
        let _ = unsafe { DestroyWindow(hwnd) };
        Err(Error::Receiver)
    }

    pub fn live(&self) -> Option<HWND> {
        self.0.filter(|&hwnd| unsafe {
            same_owner(
                GetWindowThreadProcessId(hwnd, None),
                GetCurrentThreadId(),
                self.1,
                GetPropW(hwnd, GENERATION).0 as usize,
            )
        })
    }

    pub fn close(&mut self) -> bool {
        if self.0.is_none() {
            return self.1 == 0;
        }
        let Some(hwnd) = self.live() else {
            return false;
        };
        let Ok(mark) = (unsafe { RemovePropW(hwnd, GENERATION) }) else {
            return false;
        };
        self.finish_close(mark.0 as usize, || unsafe { DestroyWindow(hwnd) }.is_ok())
    }

    fn finish_close(&mut self, removed: usize, destroy: impl FnOnce() -> bool) -> bool {
        // 标记移除后无法再验证句柄。即使毁窗失败也不重试，保留非零代次报告清理失败。
        self.0 = None;
        if removed != self.1 || !destroy() {
            return false;
        }
        self.1 = 0;
        true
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
            window: Owned::bind(hwnd)?,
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
            RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(modifiers), vk)
                .map_err(crate::win32_error_code)
        }
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        let hwnd = self.window.live().ok_or(1400u32)?;
        unsafe {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(hwnd, id).map_err(crate::win32_error_code)
        }
    }
}

impl SelectionBackend for &mut Receiver {
    fn retire_receiver(&mut self, failed_ids: Vec<i32>) -> bool {
        self.failed = failed_ids;
        self.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_same_thread_reused_slot_is_not_the_previous_owned_window() {
        assert!(same_owner(9, 9, 4, 4));
        assert!(!same_owner(9, 9, 4, 5));
        assert!(!same_owner(9, 9, 4, 0));
        assert!(!same_owner(8, 9, 4, 4));
    }

    #[test]
    fn removing_the_mark_retires_the_handle_even_if_destroy_fails() {
        for (removed, success) in [(5, true), (4, false), (4, true)] {
            let mut owned = std::mem::ManuallyDrop::new(Owned(Some(HWND(1usize as _)), 4));
            let closed = owned.finish_close(removed, || {
                assert_eq!(removed, 4, "标记不符禁止毁窗");
                success
            });
            assert_eq!(closed, removed == 4 && success);
            assert!(owned.0.is_none());
            assert_eq!(owned.close(), closed);
        }
    }
}
