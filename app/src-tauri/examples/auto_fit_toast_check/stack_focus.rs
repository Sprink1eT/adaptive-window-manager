//! 本场自有对照窗的失活或非预期输入使该场作废。
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

type Callback = unsafe extern "system" fn(*mut c_void, u32, usize, isize, usize, usize) -> isize;
const WATCH: usize = 1;

#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(hwnd: *mut c_void, callback: Callback, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: *mut c_void, callback: Callback, id: usize) -> i32;
    fn DefSubclassProc(hwnd: *mut c_void, message: u32, wparam: usize, lparam: isize) -> isize;
}

#[derive(Default)]
pub(super) struct FocusTrace {
    pub(super) next: AtomicUsize,
    pub(super) invalid: AtomicBool,
    pub(super) lost_at: Mutex<Option<Instant>>,
}

struct Watch {
    lost: Arc<AtomicBool>,
    trace: Option<Arc<FocusTrace>>,
}

pub(super) fn install(hwnd: usize, lost: Arc<AtomicBool>, trace: Option<Arc<FocusTrace>>) -> bool {
    // UI 线程持有对应窗并确认身份后安装。子类化持有一份引用直至销毁。
    let id = WATCH + usize::from(trace.is_some());
    let data = Box::into_raw(Box::new(Watch { lost, trace }));
    if unsafe { SetWindowSubclass(hwnd as *mut _, watch, id, data as usize) } != 0 {
        return true;
    }
    drop(unsafe { Box::from_raw(data) });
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
    let state = unsafe { &*(data as *const Watch) };
    let wrong_input = super::receipt_pair::ReceiptPair::default()
        .mouse_button(message, false, 0)
        .is_err();
    let deactivated = message == WM_ACTIVATE && wparam & 0xffff == 0;
    if let Some(trace) = &state.trace {
        if deactivated {
            if let Ok(mut recorded) = trace.lost_at.lock() {
                recorded.get_or_insert_with(Instant::now);
            } else {
                trace.invalid.store(true, Ordering::Release);
            }
        }
        if wrong_input
            || message == WM_NCDESTROY
            || (message == WM_ACTIVATE && !deactivated && state.lost.load(Ordering::Acquire))
            || (deactivated
                && (lparam == 0
                    || trace
                        .next
                        .compare_exchange(0, lparam as usize, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()))
        {
            trace.invalid.store(true, Ordering::Release);
        }
    }
    if deactivated || message == WM_NCDESTROY || wrong_input {
        state.lost.store(true, Ordering::Release);
    }
    if message == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(hwnd, watch, id);
            drop(Box::from_raw(data as *mut Watch));
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
