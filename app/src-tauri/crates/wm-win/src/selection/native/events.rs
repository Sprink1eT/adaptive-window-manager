//! 只订阅前台与窗口自身的建立/销毁。出上下文回调仅入队，不在 FFI 里采样或分发。
use super::Error;
use crate::window_observation::WinEventKind;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HWND, WAIT_FAILED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

const LIMIT: usize = 512;
pub(super) const PUMP_MS: u64 = 40;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Arrival {
    Ready,
    Wait(Pending),
    Interrupted,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pending {
    hwnd: HWND,
    round: u64,
    until: u64,
}

struct Foreground {
    hwnd: HWND,
    thread: u32,
    time: u32,
    // 其后同槽出现 CREATE/DESTROY 就不能把现在的分类用于这次通知。
    lifecycle_index: usize,
}

#[derive(Default)]
pub(super) struct Batch {
    pub lifecycle: Vec<(WinEventKind, HWND, u32)>,
    foreground: Vec<Foreground>,
    pub pointer: Vec<MSG>,
    pub ambiguous_key: bool,
}

impl Batch {
    // 消息取完与回读前台之间可能刚好发生一次切换。只能等下一批真实通知，
    // 不能仅凭新 HWND 采样，也不能把排在通知前的 Enter 带到下一批。
    pub fn arrival(
        &self,
        pending: Option<Pending>,
        timer: Option<(u64, u64)>,
        now: u64,
        previous: HWND,
        current: HWND,
        keyed: bool,
    ) -> Arrival {
        if self.ambiguous_key {
            return Arrival::Interrupted;
        }
        let clean = !keyed && self.pointer.is_empty() && self.lifecycle.is_empty();
        if let Some(p) = pending {
            return if clean
                && current == p.hwnd
                && now < p.until
                && timer.is_some_and(|(round, end)| round == p.round && now < end)
                && matches!(&self.foreground[..], [f] if f.hwnd == current && f.thread != 0)
            {
                Arrival::Ready
            } else {
                Arrival::Interrupted
            };
        }
        if let Some((round, end)) = timer {
            if clean
                && !self.foreground_seen()
                && now < end
                && previous != current
                && !previous.0.is_null()
                && !current.0.is_null()
            {
                return Arrival::Wait(Pending {
                    hwnd: current,
                    round,
                    until: end.min(now.saturating_add(PUMP_MS)),
                });
            }
        }
        Arrival::Ready
    }

    fn push(&mut self, event: u32, hwnd: HWND, time: u32, thread: u32) -> bool {
        if self.lifecycle.len() + self.foreground.len() >= LIMIT {
            return false;
        }
        if event == EVENT_SYSTEM_FOREGROUND {
            self.foreground.push(Foreground {
                hwnd,
                thread,
                time,
                lifecycle_index: self.lifecycle.len(),
            });
        } else {
            self.lifecycle
                .push((WinEventKind::from_event_id(event), hwnd, time));
        }
        true
    }

    pub fn last_thread(&self) -> Option<u32> {
        self.foreground.last().map(|f| f.thread)
    }

    pub fn foreground_seen(&self) -> bool {
        !self.foreground.is_empty()
    }

    // 只有确认过的系统界面才可从历史前台中略过。返回 true 时仍须向选择器交付
    // 一次真实离开，否则 Backspace 后经过任务栏再返回会一直被抑制。
    pub fn route(
        &self,
        current: HWND,
        previous: HWND,
        key: Option<u32>,
        tracked: impl Fn(HWND) -> bool,
        excluded: impl Fn(HWND, u32) -> bool,
    ) -> Result<bool, Error> {
        let late = |at| key.is_some_and(|time| (time.wrapping_sub(at) as i32) <= 0);
        if self
            .lifecycle
            .iter()
            .any(|&(_, hwnd, at)| late(at) && (hwnd == current || tracked(hwnd)))
        {
            return Err(Error::Interrupted);
        }
        if self.foreground.last().map_or(previous, |f| f.hwnd) != current {
            return Err(Error::Interrupted);
        }
        let mut departed = false;
        for f in &self.foreground {
            if f.thread == 0
                || (f.hwnd == current && Some(f.thread) != self.last_thread())
                || late(f.time)
                || self.lifecycle[f.lifecycle_index..]
                    .iter()
                    .any(|&(_, hwnd, _)| hwnd == f.hwnd)
            {
                return Err(Error::Interrupted);
            }
            if f.hwnd != current {
                if !excluded(f.hwnd, f.thread) {
                    return Err(Error::Interrupted);
                }
                departed = true;
            }
        }
        Ok(departed)
    }

    fn interrupts(&self, involved: impl Fn(HWND) -> bool) -> bool {
        self.foreground_seen() || self.lifecycle.iter().any(|&(_, hwnd, _)| involved(hwnd))
    }

    pub fn includes(&self, hwnd: HWND) -> bool {
        self.foreground.iter().any(|f| f.hwnd == hwnd)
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
    thread: u32,
    time: u32,
) {
    if object != 0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    let ok = std::panic::catch_unwind(|| {
        PENDING.with(|queue| {
            queue
                .try_borrow_mut()
                .is_ok_and(|mut batch| batch.push(event, hwnd, time, thread))
        })
    });
    if !matches!(ok, Ok(true)) {
        BROKEN.set(true);
    }
}

pub(super) struct Hooks(Vec<HWINEVENTHOOK>);

fn reset_pending() {
    PENDING.take();
    BROKEN.set(false);
}

impl Hooks {
    pub fn install() -> Result<Self, Error> {
        // 同线程重开时丢弃上一轮的事件与断流标记。装上首个钩子后不得再清空。
        reset_pending();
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
// 不向 DispatchMessage 转交热键或任意 WM_TIMER 回调。只分发提示窗绘制消息。
pub(super) fn pump(receiver: HWND) -> Option<(Batch, Option<MSG>)> {
    pump_for(receiver, None)
}
pub(super) fn pump_for(receiver: HWND, cycles: Option<HWND>) -> Option<(Batch, Option<MSG>)> {
    let mut key = None;
    let mut pointer = vec![];
    let mut ambiguous = false;
    let mut msg = MSG::default();
    for _ in 0..LIMIT {
        if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            let mut batch = PENDING.take();
            batch.pointer = pointer;
            batch.ambiguous_key = ambiguous;
            return (!BROKEN.get()).then_some((batch, key));
        }
        match msg.message {
            WM_QUIT | WM_CLOSE => return None,
            WM_HOTKEY if msg.hwnd == receiver || Some(msg.hwnd) == cycles => {
                if key.replace(msg).is_some() {
                    ambiguous = true;
                }
            }
            WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN => pointer.push(msg),
            WM_PAINT | WM_ERASEBKGND => unsafe {
                DispatchMessageW(&msg);
            },
            _ => {}
        }
    }
    None
}

// 探测或 Enter 逐窗重验也可能让系统再次进入回调。无法证明代次连续时不提交。
pub(super) fn quiet(involved: impl Fn(HWND) -> bool) -> bool {
    // 只查退出或按键。重绘请求留给消息泵，不把它当成窗口代次失效。
    let mut msg = MSG::default();
    for kind in [WM_CLOSE, WM_HOTKEY] {
        if unsafe { PeekMessageW(&mut msg, None, kind, kind, PM_NOREMOVE) }.as_bool() {
            return false;
        }
    }
    !BROKEN.get() && PENDING.with(|q| !q.borrow().interrupts(involved))
}

// 主动切换会带来预期的前台通知，回读仍必须拒绝同时到达的代次变化。
pub(super) fn continuous(involved: impl Fn(HWND) -> bool) -> bool {
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, WM_CLOSE, WM_CLOSE, PM_NOREMOVE);
    }
    !BROKEN.get() && PENDING.with(|q| !q.borrow().lifecycle.iter().any(|&(_, h, _)| involved(h)))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_does_not_inherit_queue_or_overflow() {
        let h = HWND(1usize as _);
        PENDING.with(|q| {
            let mut b = q.borrow_mut();
            b.push(EVENT_OBJECT_CREATE, h, 1, 42);
            b.push(EVENT_SYSTEM_FOREGROUND, h, 2, 42);
        });
        BROKEN.set(true);
        reset_pending();
        assert!(!BROKEN.get());
        assert!(!PENDING.take().interrupts(|_| true));
    }

    impl Batch {
        fn coherent(&self, current: HWND, previous: HWND, key: Option<u32>) -> bool {
            self.route(current, previous, key, |_| false, |_, _| false)
                .is_ok()
        }
    }

    #[test]
    fn ordered_lifecycle_and_bounded_queue() {
        let mut b = Batch::default();
        let hwnd = HWND(1usize as _);
        assert!(b.push(EVENT_OBJECT_DESTROY, hwnd, 1, 42));
        assert!(b.push(EVENT_SYSTEM_FOREGROUND, hwnd, 2, 42));
        assert!(b.push(EVENT_OBJECT_CREATE, hwnd, 3, 42));
        assert_eq!(
            b.lifecycle,
            [
                (WinEventKind::Destroyed, hwnd, 1),
                (WinEventKind::Created, hwnd, 3)
            ]
        );
        // 按键插队时不能把同槽新代当作按键前的成员。
        assert!(!b.coherent(hwnd, hwnd, Some(3)));
        assert!(!b.coherent(hwnd, hwnd, Some(4)));
        for _ in 3..LIMIT {
            assert!(b.push(EVENT_OBJECT_CREATE, hwnd, 3, 42));
        }
        assert!(!b.push(EVENT_OBJECT_CREATE, hwnd, 3, 42));
    }

    #[test]
    fn verified_switcher_between_a_and_b_does_not_cancel() {
        let a = HWND(1usize as _);
        let switcher = HWND(2usize as _);
        let b = HWND(3usize as _);
        let mut batch = Batch::default();
        batch.push(EVENT_SYSTEM_FOREGROUND, switcher, 5, 42);
        batch.push(EVENT_SYSTEM_FOREGROUND, b, 6, 42);
        let excluded = |h, t| h == switcher && t == 42;
        assert_eq!(batch.route(b, a, Some(7), |_| false, excluded), Ok(true));
        assert_eq!(batch.route(b, b, None, |_| false, excluded), Ok(true));
        assert!(batch.route(b, a, Some(6), |_| false, excluded).is_err());
        assert!(batch.route(b, a, None, |_| false, |_, _| false).is_err());
        batch.push(EVENT_OBJECT_DESTROY, switcher, 8, 42);
        assert!(batch.route(b, a, None, |_| false, excluded).is_err());
    }

    #[test]
    fn switcher_then_actual_window_adds_in_order_and_releases_backspace_suppression() {
        use wm_core::auto_fit_policy::{WindowId, WindowInstance};
        use wm_core::selection::{Event, Groups, Selection, Setup, Target};
        let id = |n| WindowInstance {
            window_id: WindowId::new(n).unwrap(),
            generation: 1,
        };
        let a = HWND(1usize as _);
        let b = HWND(2usize as _);
        let shell = HWND(3usize as _);
        let mut batch = Batch::default();
        batch.push(EVENT_SYSTEM_FOREGROUND, shell, 1, 42);
        batch.push(EVENT_SYSTEM_FOREGROUND, b, 2, 42);
        let mut selection = Selection::default();
        let mut groups = Groups::new();
        let round = selection
            .start(0, Target::Ordinary(id(1)), Setup::Ready, &groups)
            .changed
            .unwrap()
            .round;
        for (now, previous) in [(2, a), (6, b)] {
            let departed = batch
                .route(b, previous, None, |_| false, |h, t| h == shell && t == 42)
                .unwrap();
            let deadline = selection.deadline_ms();
            for target in super::super::foreground_targets(departed, Some(Target::Protected(id(2))))
            {
                selection.apply(round, now, Event::Foreground(target), &mut groups);
                if target == Target::Excluded {
                    assert_eq!(selection.deadline_ms(), deadline);
                }
            }
            assert_eq!(selection.members(), &[id(1), id(2)]);
            selection.apply(round, now + 1, Event::Backspace, &mut groups);
        }
    }

    #[test]
    fn empty_batch_then_one_matching_notice_preserves_selection() {
        let b = HWND(2usize as _);
        let c = HWND(3usize as _);
        let empty = Batch::default();
        let timer = Some((7, 30_000));
        // 前台已是 C，空批本身仍不能作为证据。
        assert!(!empty.coherent(c, b, None));
        let Arrival::Wait(pending) = empty.arrival(None, timer, 10, b, c, false) else {
            panic!("the empty batch would cancel before C's notification");
        };
        let mut next = Batch::default();
        next.push(EVENT_SYSTEM_FOREGROUND, c, 10, 42);
        assert_eq!(
            next.arrival(Some(pending), timer, 13, b, c, false),
            Arrival::Ready
        );
        assert_eq!(next.last_thread(), Some(42));
        assert!(next.coherent(c, b, None));
    }

    #[test]
    fn only_a_live_selection_and_an_empty_batch_can_wait() {
        let b = HWND(2usize as _);
        let c = HWND(3usize as _);
        let null = HWND(std::ptr::null_mut());
        let timer = Some((7, 20));
        let mut batch = Batch::default();
        for (clock, from, to, keyed) in [
            (None, b, c, false),
            (Some((7, 10)), b, c, false),
            (timer, b, null, false),
            (timer, null, c, false),
            (timer, b, b, false),
            (timer, b, c, true),
        ] {
            assert_eq!(
                batch.arrival(None, clock, 10, from, to, keyed),
                Arrival::Ready
            );
        }
        assert!(!batch.coherent(c, b, Some(10)));
        batch.pointer.push(MSG::default());
        assert_eq!(batch.arrival(None, timer, 10, b, c, false), Arrival::Ready);
        batch.pointer.clear();
        batch.push(EVENT_OBJECT_DESTROY, b, 10, 42);
        assert_eq!(batch.arrival(None, timer, 10, b, c, false), Arrival::Ready);
    }

    #[test]
    fn waiting_never_renews_or_accepts_other_events() {
        let b = HWND(2usize as _);
        let c = HWND(3usize as _);
        let timer = Some((7, 100));
        let pending = || {
            let empty = Batch::default();
            let Arrival::Wait(p) = empty.arrival(None, timer, 10, b, c, false) else {
                panic!();
            };
            Some(p)
        };
        let reject = |batch: &Batch| {
            assert_eq!(
                batch.arrival(pending(), timer, 12, b, c, false),
                Arrival::Interrupted
            );
        };
        reject(&Batch::default());
        for (hwnd, tid) in [(b, 42), (c, 0), (c, 42)] {
            let mut batch = Batch::default();
            batch.push(EVENT_SYSTEM_FOREGROUND, hwnd, 10, tid);
            if hwnd != c || tid == 0 {
                reject(&batch);
            }
            batch.push(EVENT_SYSTEM_FOREGROUND, c, 11, 42);
            reject(&batch);
        }
        let mut next = Batch::default();
        next.push(EVENT_SYSTEM_FOREGROUND, c, 10, 42);
        for (clock, now, current, keyed) in [
            (None, 12, c, false),
            (Some((8, 100)), 12, c, false),
            (Some((7, 12)), 12, c, false),
            (timer, 10 + PUMP_MS, c, false),
            (timer, 12, b, false),
            (timer, 12, c, true),
        ] {
            assert_eq!(
                next.arrival(pending(), clock, now, b, current, keyed),
                Arrival::Interrupted
            );
        }
        next.ambiguous_key = true;
        reject(&next);
        next.ambiguous_key = false;
        next.pointer.push(MSG::default());
        reject(&next);
        next.pointer.clear();
        next.push(EVENT_OBJECT_DESTROY, c, 11, 42);
        next.push(EVENT_OBJECT_CREATE, c, 12, 43);
        reject(&next);
        assert_eq!(next.lifecycle.len(), 2);
    }

    #[test]
    fn unrelated_background_destroy_after_enter_does_not_cancel() {
        let a = HWND(1usize as _);
        let other = HWND(2usize as _);
        let mut batch = Batch::default();
        batch.push(EVENT_OBJECT_DESTROY, other, 9, 42);
        assert!(batch.coherent(a, a, Some(7)));
        assert!(!batch.interrupts(|h| h == a));
        assert!(batch.interrupts(|h| h == other));
        assert!(batch
            .route(a, a, Some(7), |h| h == other, |_, _| false)
            .is_err());
    }

    #[test]
    fn two_foregrounds_are_already_ambiguous_before_the_next_enter() {
        let a = HWND(1usize as _);
        let b = HWND(2usize as _);
        let c = HWND(3usize as _);
        let mut batch = Batch::default();
        batch.push(EVENT_SYSTEM_FOREGROUND, b, 5, 42);
        assert!(batch.coherent(b, a, None));
        assert!(!batch.coherent(c, a, None));
        batch.push(EVENT_SYSTEM_FOREGROUND, c, 6, 42);
        assert!(!batch.coherent(c, a, None));
        // 撤回后经过排除项再返回的通知也不能合并成前台未变。
        batch.push(EVENT_SYSTEM_FOREGROUND, a, 7, 42);
        assert!(!batch.coherent(a, a, None));
    }

    #[test]
    fn last_foreground_thread_must_be_known_and_consistent_for_the_same_slot() {
        let a = HWND(1usize as _);
        let h = HWND(2usize as _);
        for thread in [0, 42] {
            let mut batch = Batch::default();
            batch.push(EVENT_SYSTEM_FOREGROUND, h, 3, thread);
            assert_eq!(batch.coherent(h, a, Some(4)), thread != 0);
            batch.push(EVENT_SYSTEM_FOREGROUND, h, 4, 43);
            assert!(!batch.coherent(h, a, Some(5)));
        }
    }

    #[test]
    fn priority_key_does_not_confirm_later_or_ambiguous_foreground() {
        let a = HWND(1usize as _);
        let b = HWND(2usize as _);
        let mut pending = Batch::default();
        assert!(!pending.coherent(b, a, Some(1)));
        pending.push(EVENT_SYSTEM_FOREGROUND, b, u32::MAX, 42);
        assert!(pending.coherent(b, a, Some(1)));
        assert!(!pending.coherent(b, a, Some(u32::MAX)));
        assert!(!pending.coherent(b, a, Some(u32::MAX - 1)));
        assert!(!pending.coherent(a, a, Some(1)));
        pending.push(EVENT_SYSTEM_FOREGROUND, a, 2, 42);
        assert!(!pending.coherent(a, a, Some(3)));
    }
}
