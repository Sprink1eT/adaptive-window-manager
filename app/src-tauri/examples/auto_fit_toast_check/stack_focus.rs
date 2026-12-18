//! 本场自有对照窗的失活或非预期输入使该场作废。
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Callback = unsafe extern "system" fn(*mut c_void, u32, usize, isize, usize, usize) -> isize;
const WATCH: usize = 1;

#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(hwnd: *mut c_void, callback: Callback, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: *mut c_void, callback: Callback, id: usize) -> i32;
    fn DefSubclassProc(hwnd: *mut c_void, message: u32, wparam: usize, lparam: isize) -> isize;
}

pub(super) fn install(hwnd: usize, lost: Arc<AtomicBool>) -> bool {
    // UI 线程持有对应窗并确认身份后安装。子类化持有一份引用直至销毁。
    let data = Arc::into_raw(lost);
    if unsafe { SetWindowSubclass(hwnd as *mut _, watch, WATCH, data as usize) } != 0 {
        return true;
    }
    drop(unsafe { Arc::from_raw(data) });
    false
}

unsafe extern "system" fn watch(
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    data: usize,
) -> isize {
    const WM_ACTIVATE: u32 = 0x0006;
    const WM_NCDESTROY: u32 = 0x0082;
    let lost = data as *const AtomicBool;
    let wrong_input = super::receipt_pair::ReceiptPair::default()
        .mouse_button(message, false, 0)
        .is_err();
    if (message == WM_ACTIVATE && wparam & 0xffff == 0) || message == WM_NCDESTROY || wrong_input {
        unsafe { &*lost }.store(true, Ordering::Release);
    }
    if message == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(hwnd, watch, id);
            drop(Arc::from_raw(lost));
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
