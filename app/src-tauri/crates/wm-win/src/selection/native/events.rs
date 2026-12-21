//! 只订阅前台与窗口自身的建立/销毁。出上下文回调仅入队，不在 FFI 里采样或分发。
use super::Error;
use crate::window_observation::WinEventKind;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HWND, WAIT_FAILED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

const LIMIT: usize = 512;

#[derive(Default)]
pub(super) struct Batch {
    pub lifecycle: Vec<(WinEventKind, HWND)>,
    foreground: Option<(HWND, u32)>,
    last_lifecycle: Option<u32>,
    ambiguous: bool,
}

impl Batch {
    fn push(&mut self, event: u32, hwnd: HWND, time: u32) -> bool {
        if event == EVENT_SYSTEM_FOREGROUND {
            self.ambiguous |= self.foreground.is_some_and(|(old, _)| old != hwnd);
            self.foreground = Some((hwnd, time));
        } else if self.lifecycle.len() < LIMIT {
            self.last_lifecycle = Some(time);
            self.lifecycle
                .push((WinEventKind::from_event_id(event), hwnd));
        } else {
            return false;
        }
        true
    }

    pub fn foreground_seen(&self) -> bool {
        self.foreground.is_some()
    }

    // 不把按键之后才出现的新前台补到按键之前。时间仅用于拒绝乱序，不用于裁决截止。
    pub fn coherent(&self, current: HWND, previous: HWND, key: Option<u32>) -> bool {
        let precedes_key = |at| key.is_none_or(|time| (time.wrapping_sub(at) as i32) > 0);
        !self.ambiguous
            && self.last_lifecycle.is_none_or(precedes_key)
            && match self.foreground {
                Some((hwnd, at)) => hwnd == current && precedes_key(at),
                None => previous == current,
            }
    }
}

thread_local! {
    static PENDING: RefCell<Batch> = RefCell::new(Batch::default());
    static BROKEN: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn notify(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    time: u32,
) {
    if object != 0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    let ok = std::panic::catch_unwind(|| {
        PENDING.with(|queue| {
            queue
                .try_borrow_mut()
                .is_ok_and(|mut batch| batch.push(event, hwnd, time))
        })
    });
    if !matches!(ok, Ok(true)) {
        BROKEN.set(true);
    }
}

pub(super) struct Hooks(Vec<HWINEVENTHOOK>);

impl Hooks {
    pub fn install() -> Result<Self, Error> {
        let mut hooks = Self(vec![]);
        for (first, last, flags) in [
            (
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_DESTROY,
                WINEVENT_SKIPOWNPROCESS,
            ),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
        ] {
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(notify),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | flags,
                )
            };
            if hook.0.is_null() {
                return Err(if hooks.close() {
                    Error::Observer
                } else {
                    Error::Cleanup
                });
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }

    pub fn close(&mut self) -> bool {
        self.0
            .retain(|&hook| !unsafe { UnhookWinEvent(hook) }.as_bool());
        self.0.is_empty()
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) fn wait(ms: u32) -> bool {
    unsafe {
        MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) != WAIT_FAILED
    }
}

// WM_HOTKEY 可插队。先取出但不执行，继续泵完通知，再交回一批做串行裁决。
// 不向 DispatchMessage 转交热键或任意 WM_TIMER 回调。此线程只托管两个 STATIC。
pub(super) fn pump(receiver: HWND) -> Option<(Batch, Option<MSG>)> {
    let mut key = None;
    let mut msg = MSG::default();
    for _ in 0..LIMIT {
        if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            return (!BROKEN.get()).then(|| (PENDING.take(), key));
        }
        match msg.message {
            WM_QUIT | WM_CLOSE => return None,
            WM_HOTKEY if msg.hwnd == receiver => {
                if key.replace(msg).is_some() {
                    return None;
                }
            }
            WM_PAINT | WM_ERASEBKGND => unsafe {
                DispatchMessageW(&msg);
            },
            _ => {}
        }
    }
    None
}

// 探测或 Enter 逐窗重验也可能让系统再次进入回调。无法证明代次连续时不提交。
pub(super) fn quiet() -> bool {
    let mut msg = MSG::default();
    if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) }.as_bool() {
        return false;
    }
    !BROKEN.get()
        && PENDING.with(|q| {
            let b = q.borrow();
            b.lifecycle.is_empty() && b.foreground.is_none()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_lifecycle_and_bounded_queue() {
        let mut b = Batch::default();
        let hwnd = HWND(1usize as _);
        assert!(b.push(EVENT_OBJECT_DESTROY, hwnd, 1));
        assert!(b.push(EVENT_SYSTEM_FOREGROUND, hwnd, 2));
        assert!(b.push(EVENT_OBJECT_CREATE, hwnd, 3));
        assert_eq!(
            b.lifecycle,
            [
                (WinEventKind::Destroyed, hwnd),
                (WinEventKind::Created, hwnd)
            ]
        );
        // 按键插队时不能把同槽新代当作按键前的成员。
        assert!(!b.coherent(hwnd, hwnd, Some(3)));
        assert!(b.coherent(hwnd, hwnd, Some(4)));
        for _ in 2..LIMIT {
            assert!(b.push(EVENT_OBJECT_CREATE, hwnd, 3));
        }
        assert!(!b.push(EVENT_OBJECT_CREATE, hwnd, 3));
    }

    #[test]
    fn two_foregrounds_are_already_ambiguous_before_the_next_enter() {
        let a = HWND(1usize as _);
        let b = HWND(2usize as _);
        let c = HWND(3usize as _);
        let mut batch = Batch::default();
        batch.push(EVENT_SYSTEM_FOREGROUND, b, 5);
        assert!(batch.coherent(b, a, None));
        assert!(!batch.coherent(c, a, None));
        batch.push(EVENT_SYSTEM_FOREGROUND, c, 6);
        assert!(!batch.coherent(c, a, None));
        // 撤回后经过排除项再返回的通知也不能合并成前台未变。
        batch.push(EVENT_SYSTEM_FOREGROUND, a, 7);
        assert!(!batch.coherent(a, a, None));
    }

    #[test]
    fn priority_key_does_not_confirm_later_or_ambiguous_foreground() {
        let a = HWND(1usize as _);
        let b = HWND(2usize as _);
        let mut pending = Batch::default();
        assert!(!pending.coherent(b, a, Some(1)));
        pending.push(EVENT_SYSTEM_FOREGROUND, b, u32::MAX);
        assert!(pending.coherent(b, a, Some(1)));
        assert!(!pending.coherent(b, a, Some(u32::MAX)));
        assert!(!pending.coherent(b, a, Some(u32::MAX - 1)));
        assert!(!pending.coherent(a, a, Some(1)));
        pending.push(EVENT_SYSTEM_FOREGROUND, a, 2);
        assert!(!pending.coherent(a, a, Some(3)));
    }
}
