//! 仅记录同一 Case 自建靶窗收到的消息。记录器不是写许可来源。
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::null_mut;

use super::{
    show_hosted, unique_class_name, CreateReq, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GetModuleHandleW, IsWindow, RegisterClassW, UnregisterClassW, WndClassW,
};
use crate::hosted_gate::OwnedTarget;
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;
use wm_win::window_actions::monotonic_ms;
use wm_win::window_snapshot::{verify_window_identity, WindowIdentity};

const CAPACITY: usize = 128;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_SHOWWINDOW: u32 = 0x0018;
const WM_WINDOWPOSCHANGED: u32 = 0x0047;
const WM_NCCREATE: u32 = 0x0081;
const WM_NCDESTROY: u32 = 0x0082;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Created,
    Showing,
    Hiding,
    FocusGained,
    FocusLost,
    PositionChanged,
    Destroyed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Event {
    elapsed_ms: u64,
    kind: Kind,
}

pub(crate) struct Receipt {
    generation: usize,
    events: Vec<Event>,
}

impl Receipt {
    pub(crate) fn report(&self, outer: Rect) {
        println!(
            "VM184 contrast_snapshot role=target generation={} outer=({},{},{},{})",
            self.generation, outer.x, outer.y, outer.width, outer.height
        );
        for event in &self.events {
            println!(
                "VM184 contrast role=target generation={} elapsed_ms={} message={:?}",
                self.generation, event.elapsed_ms, event.kind
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Creating,
    Hidden,
    Bound,
    Showing,
    Active,
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeWindow {
    Pending,
    Live(usize),
    Gone(usize),
}

struct Capture {
    generation: usize,
    origin_ms: u64,
    phase: Phase,
    window: NativeWindow,
    events: Vec<Event>,
    valid: bool,
}

impl Capture {
    fn new(generation: usize, origin_ms: u64) -> Self {
        Self {
            generation,
            origin_ms,
            phase: Phase::Creating,
            window: NativeWindow::Pending,
            events: Vec::with_capacity(CAPACITY),
            valid: generation != 0,
        }
    }

    fn append(&mut self, now_ms: u64, kind: Kind) {
        let Some(elapsed_ms) = now_ms.checked_sub(self.origin_ms) else {
            self.valid = false;
            return;
        };
        if self.events.len() >= CAPACITY
            || self
                .events
                .last()
                .is_some_and(|entry| entry.elapsed_ms > elapsed_ms)
        {
            self.valid = false;
        }
        if self.valid {
            self.events.push(Event { elapsed_ms, kind });
        }
    }

    fn connect(&mut self, hwnd: usize, generation: usize, now_ms: u64) -> bool {
        if !self.valid
            || hwnd == 0
            || generation != self.generation
            || self.window != NativeWindow::Pending
            || self.phase != Phase::Creating
        {
            self.valid = false;
            return false;
        }
        self.window = NativeWindow::Live(hwnd);
        self.append(now_ms, Kind::Created);
        true
    }

    fn event(&mut self, hwnd: usize, now_ms: u64, kind: Kind) {
        if self.window != NativeWindow::Live(hwnd) {
            self.valid = false;
            return;
        }
        if kind == Kind::Destroyed {
            // 即使样本已失效，也必须停止对这个原生句柄做主动操作。
            self.window = NativeWindow::Gone(hwnd);
            self.valid &= self.phase == Phase::Closing;
        } else if self.phase == Phase::Closing {
            return;
        } else if matches!(self.phase, Phase::Creating | Phase::Hidden | Phase::Bound)
            && matches!(kind, Kind::Showing | Kind::FocusGained)
        {
            self.valid = false;
        }
        self.append(now_ms, kind);
    }

    fn confirm_binding(&mut self, property_registered: bool) -> bool {
        if !property_registered {
            self.valid = false;
            return false;
        }
        self.phase = Phase::Bound;
        true
    }

    fn begin_show(&mut self, hwnd: usize, generation: usize) -> bool {
        let allowed = self.valid
            && self.generation == generation
            && self.window == NativeWindow::Live(hwnd)
            && self.phase == Phase::Bound;
        if allowed {
            self.phase = Phase::Showing;
        }
        allowed
    }

    fn confirm_show(&mut self, hwnd: usize) -> bool {
        let shown = self.valid
            && self.phase == Phase::Showing
            && self.window == NativeWindow::Live(hwnd)
            && self.events.iter().any(|event| event.kind == Kind::Showing);
        if shown {
            self.phase = Phase::Active;
        }
        shown
    }

    fn complete(self, hwnd: usize, destroyed: bool) -> Result<Receipt, &'static str> {
        if !destroyed {
            return Err("contrast_cleanup");
        }
        if self.valid
            && self.phase == Phase::Closing
            && self.window == NativeWindow::Gone(hwnd)
            && self.events.iter().any(|event| event.kind == Kind::Showing)
            && self
                .events
                .last()
                .is_some_and(|event| event.kind == Kind::Destroyed)
        {
            Ok(Receipt {
                generation: self.generation,
                events: self.events,
            })
        } else {
            Err("contrast_evidence")
        }
    }
}

struct Session {
    class: Vec<u16>,
    instance: *mut c_void,
    capture: Capture,
    owner: Option<OwnedTarget>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static LOST_SAMPLE: Cell<bool> = const { Cell::new(false) };
    static LOST_LIFETIME: Cell<bool> = const { Cell::new(false) };
}

// CREATESTRUCTW 的第一个字段是 CreateWindowExW 传入的 lpCreateParams。
// 只在自有类收到同步 WM_NCCREATE 时读取这个不透明值，不解引用传入的代次。
#[repr(C)]
struct CreateParams {
    token: *mut c_void,
}

unsafe extern "system" fn target_proc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize {
    let kind = match msg {
        WM_NCCREATE => Kind::Created,
        WM_NCDESTROY => Kind::Destroyed,
        WM_SHOWWINDOW if w == 0 => Kind::Hiding,
        WM_SHOWWINDOW => Kind::Showing,
        WM_SETFOCUS => Kind::FocusGained,
        WM_KILLFOCUS => Kind::FocusLost,
        WM_WINDOWPOSCHANGED => Kind::PositionChanged,
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    };
    let now_ms = monotonic_ms();
    if kind == Kind::Created {
        let accepted = in_callback(|session| {
            let capture = &mut session.capture;
            if capture.window != NativeWindow::Pending || capture.phase != Phase::Creating || l == 0
            {
                capture.valid = false;
                return false;
            }
            let generation = unsafe { (*(l as *const CreateParams)).token } as usize;
            capture.connect(hwnd as usize, generation, now_ms)
        });
        // 无 Case 认领的创建必须失败，其余消息照常转发。
        if accepted != Some(true) {
            return 0;
        }
    } else {
        let removal = in_callback(|session| {
            let same_live = session.capture.window == NativeWindow::Live(hwnd as usize);
            session.capture.event(hwnd as usize, now_ms, kind);
            if same_live && kind == Kind::Destroyed {
                return session.owner.take();
            }
            None
        })
        .flatten();
        if removal.is_some_and(|owner| !owner.remove_from_own_window(hwnd as usize)) {
            let _ = LOST_SAMPLE.try_with(|lost| lost.set(true));
        }
    }
    // 默认过程可能再次派发消息。这里没有持有槽借用，嵌套消息顺序可被记录。
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn in_callback<T>(observe: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSION
        .try_with(|slot| {
            let Ok(mut slot) = slot.try_borrow_mut() else {
                let _ = LOST_LIFETIME.try_with(|lost| lost.set(true));
                return None;
            };
            slot.as_mut().map(observe)
        })
        .ok()
        .flatten()
}

pub(super) fn create(req: &CreateReq, generation: usize) -> Result<usize, &'static str> {
    if generation == 0 || SESSION.with(|slot| slot.borrow().is_some()) {
        return Err("contrast_generation");
    }
    let class = unique_class_name();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let registration = WndClassW {
        style: 0,
        wndproc: Some(target_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: null_mut(),
        menu_name: std::ptr::null(),
        class_name: class.as_ptr(),
    };
    if instance.is_null() || unsafe { RegisterClassW(&registration) } == 0 {
        return Err("contrast_class_register");
    }
    let class_ptr = class.as_ptr();
    LOST_SAMPLE.set(false);
    LOST_LIFETIME.set(false);
    SESSION.replace(Some(Session {
        class,
        instance,
        capture: Capture::new(generation, monotonic_ms()),
        owner: None,
    }));
    let empty = [0u16];
    let hwnd = unsafe {
        CreateWindowExW(
            req.ex_style,
            class_ptr,
            empty.as_ptr(),
            req.style,
            req.x,
            req.y,
            req.width,
            req.height,
            null_mut(),
            null_mut(),
            instance,
            generation as *mut c_void,
        )
    } as usize;
    let connected = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(session) = slot.as_mut() else {
            return false;
        };
        let capture = &mut session.capture;
        if hwnd == 0
            || capture.window != NativeWindow::Live(hwnd)
            || !capture.valid
            || LOST_SAMPLE.get()
            || LOST_LIFETIME.get()
        {
            return false;
        }
        capture.phase = Phase::Hidden;
        true
    });
    if connected {
        Ok(hwnd)
    } else {
        retire_residual();
        Err("contrast_create")
    }
}

pub(super) fn bind(
    hwnd: usize,
    generation: usize,
    identity: WindowIdentity,
) -> Option<OwnedTarget> {
    if LOST_SAMPLE.get() || LOST_LIFETIME.get() {
        return None;
    }
    let matches = SESSION.with(|slot| {
        slot.borrow().as_ref().is_some_and(|session| {
            session.capture.valid
                && session.capture.generation == generation
                && session.capture.phase == Phase::Hidden
                && session.capture.window == NativeWindow::Live(hwnd)
        })
    });
    if !matches || verify_window_identity(HWND(hwnd as *mut c_void), &identity).is_err() {
        return None;
    }
    // HWND 的出生、属性登记和销毁都由同一 UI 线程串行处理。
    let owned = OwnedTarget::register(identity, hwnd, generation)?;
    SESSION
        .with(|slot| {
            let mut slot = slot.borrow_mut();
            let session = slot.as_mut()?;
            session.owner = Some(owned);
            session.capture.phase = Phase::Bound;
            Some(owned)
        })
        .filter(|owned| owned.verified_for(hwnd))
}

pub(super) fn show(hwnd: usize, generation: usize) -> bool {
    if LOST_SAMPLE.get() || LOST_LIFETIME.get() {
        return false;
    }
    let Some(owned) = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut()?;
        let owner = session.owner?;
        session
            .capture
            .begin_show(hwnd, generation)
            .then_some(owner)
    }) else {
        return false;
    };
    if !owned.verified_for(hwnd) {
        return false;
    }
    if !show_hosted(hwnd, owned.stamp) {
        return false;
    }
    let active = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(session) = slot.as_mut() else {
            return false;
        };
        let capture = &mut session.capture;
        !LOST_SAMPLE.get() && !LOST_LIFETIME.get() && capture.confirm_show(hwnd)
    });
    active && owned.verified_for(hwnd)
}

pub(super) fn close(
    hwnd: usize,
    generation: usize,
    owned: Option<OwnedTarget>,
) -> Result<Receipt, &'static str> {
    let expected = SESSION.with(|slot| {
        let slot = slot.borrow();
        slot.as_ref().is_some_and(|session| {
            session.capture.generation == generation
                && matches!(session.capture.window, NativeWindow::Live(raw) | NativeWindow::Gone(raw) if raw == hwnd)
        })
    });
    if !expected {
        return Err("contrast_generation");
    }
    let verified = owned.is_some_and(|owned| {
        let same_active_owner = SESSION.with(|slot| {
            let slot = slot.borrow();
            slot.as_ref().is_some_and(|session| {
                session.capture.phase == Phase::Active
                    && session.capture.window == NativeWindow::Live(hwnd)
                    && session.owner.is_some_and(|previous| {
                        previous.stamp == owned.stamp && previous.identity == owned.identity
                    })
            })
        });
        same_active_owner && !LOST_LIFETIME.get() && owned.verified_for(hwnd)
    });
    let class_receipt = retire();
    let Some((session, destroyed)) = class_receipt else {
        // 保留槽等待清退；注销失败优先报告，不可用样本替代。
        return Err("contrast_cleanup");
    };
    if !verified || LOST_SAMPLE.get() || LOST_LIFETIME.get() {
        return Err("contrast_evidence");
    }
    session.capture.complete(hwnd, destroyed)
}

// 正常和异常清退共用路径。没有独立的活动原生实例证明时，不再对旧句柄调用销毁。
fn class_retired(unregister: impl FnOnce() -> bool) -> Result<(), &'static str> {
    unregister().then_some(()).ok_or("contrast_cleanup")
}

fn retire() -> Option<(Session, bool)> {
    let (window, class, instance) = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut()?;
        session.capture.phase = Phase::Closing;
        Some((
            session.capture.window,
            session.class.as_ptr(),
            session.instance,
        ))
    })?;
    let destroyed = match window {
        NativeWindow::Live(hwnd) if !LOST_LIFETIME.get() => {
            let native = hwnd as *mut c_void;
            unsafe { DestroyWindow(native) != 0 && IsWindow(native) == 0 }
        }
        _ => false,
    };
    // 注销成功也确认该类没有活窗。失败则保留槽，让 UI 线程退出时走同一路径。
    class_retired(|| unsafe { UnregisterClassW(class, instance) != 0 }).ok()?;
    SESSION.take().map(|session| (session, destroyed))
}

pub(super) fn retire_residual() -> bool {
    SESSION.with(|slot| slot.borrow().is_none()) || retire().is_some()
}

/// 线程内无法证明没有活窗时，只把类名移交 join 方，不移交窗口句柄。
pub(crate) struct DeferredClass {
    class: Vec<u16>,
    instance: usize,
}

impl DeferredClass {
    pub(crate) fn unregister(self) -> bool {
        unsafe { UnregisterClassW(self.class.as_ptr(), self.instance as *mut c_void) != 0 }
    }
}

pub(super) fn defer_class_until_thread_exit() -> Option<DeferredClass> {
    SESSION.take().map(|session| DeferredClass {
        class: session.class,
        instance: session.instance as usize,
    })
}

#[cfg(test)]
mod contrast_lifecycle_tests {
    use super::*;

    fn hidden() -> Capture {
        let mut capture = Capture::new(7, 100);
        assert!(capture.connect(12, 7, 101));
        capture.phase = Phase::Hidden;
        capture
    }

    fn showing() -> Capture {
        let mut capture = hidden();
        assert!(capture.confirm_binding(true));
        assert!(capture.begin_show(12, 7));
        capture
    }

    #[test]
    fn ordered_lifecycle_emits_relative_observations() {
        let mut capture = showing();
        capture.event(12, 102, Kind::Showing);
        capture.event(12, 103, Kind::PositionChanged);
        assert!(capture.confirm_show(12));
        capture.event(12, 103, Kind::FocusGained);
        capture.event(12, 105, Kind::FocusLost);
        capture.phase = Phase::Closing;
        capture.event(12, 106, Kind::Hiding); // 清退阶段只接收销毁消息。
        capture.event(12, 107, Kind::Destroyed);
        let receipt = capture.complete(12, true).unwrap();
        assert_eq!(receipt.generation, 7);
        assert_eq!(
            receipt
                .events
                .iter()
                .map(|entry| (entry.elapsed_ms, entry.kind))
                .collect::<Vec<_>>(),
            [
                (1, Kind::Created),
                (2, Kind::Showing),
                (3, Kind::PositionChanged),
                (3, Kind::FocusGained),
                (5, Kind::FocusLost),
                (7, Kind::Destroyed)
            ]
        );
    }

    #[test]
    fn property_failure_cannot_enter_display() {
        let mut capture = hidden();
        assert!(!capture.confirm_binding(false));
        assert_eq!(capture.phase, Phase::Hidden);
        assert!(!capture.begin_show(12, 7));
    }

    #[test]
    fn unregister_failure_requires_retirement_retry() {
        assert_eq!(class_retired(|| false), Err("contrast_cleanup"));
        assert_eq!(class_retired(|| true), Ok(()));
    }

    #[test]
    fn rejects_wrong_creation_token_and_reused_handle() {
        let mut capture = Capture::new(7, 100);
        assert!(!capture.connect(12, 6, 101));
        assert!(!capture.connect(12, 7, 101));
        let mut capture = hidden();
        capture.event(12, 104, Kind::Destroyed);
        assert_eq!(capture.window, NativeWindow::Gone(12));
        assert!(!capture.connect(12, 7, 105));
        assert!(!capture.begin_show(12, 7));
        assert!(capture.complete(12, true).is_err());
    }

    #[test]
    fn requires_bound_instance_and_same_show_message() {
        let mut capture = hidden();
        assert!(!capture.begin_show(12, 7));
        assert!(capture.confirm_binding(true));
        assert!(!capture.begin_show(13, 7));
        assert!(!capture.begin_show(12, 8));
        assert!(capture.begin_show(12, 7));
        assert!(!capture.begin_show(12, 7));
        assert!(!capture.confirm_show(12));
        capture.event(13, 102, Kind::Showing);
        capture.event(12, 103, Kind::Showing);
        assert!(!capture.confirm_show(12));
    }

    #[test]
    fn early_and_duplicate_destruction_fail_closed() {
        let mut capture = showing();
        capture.event(12, 102, Kind::Showing);
        assert!(capture.confirm_show(12));
        capture.event(12, 103, Kind::Destroyed);
        capture.phase = Phase::Closing;
        assert!(capture.complete(12, true).is_err());
        let mut capture = showing();
        capture.event(12, 102, Kind::Showing);
        assert!(capture.confirm_show(12));
        capture.phase = Phase::Closing;
        capture.event(12, 103, Kind::Destroyed);
        capture.event(12, 104, Kind::Destroyed);
        assert!(capture.complete(12, true).is_err());
    }

    #[test]
    fn capacity_and_reversed_time_fail_without_losing_window_retirement() {
        let mut capture = showing();
        capture.event(12, 102, Kind::Showing);
        assert!(capture.confirm_show(12));
        for _ in 0..CAPACITY {
            capture.event(12, 103, Kind::PositionChanged);
        }
        assert_eq!(capture.events.len(), CAPACITY);
        capture.phase = Phase::Closing;
        capture.event(12, 104, Kind::Destroyed);
        assert_eq!(capture.window, NativeWindow::Gone(12));
        assert!(capture.complete(12, true).is_err());

        let mut capture = showing();
        capture.event(12, 103, Kind::Showing);
        capture.event(12, 102, Kind::PositionChanged);
        assert!(!capture.confirm_show(12));
    }

    #[test]
    fn callback_borrow_is_released_before_forwarding_and_collision_latches() {
        SESSION.replace(Some(Session {
            class: Vec::new(),
            instance: null_mut(),
            capture: showing(),
            owner: None,
        }));
        LOST_LIFETIME.set(false);
        // 用纯回调替身表示 DefWindowProcW 可能同步发回位置消息。
        let forward =
            || in_callback(|session| session.capture.event(12, 103, Kind::PositionChanged));
        assert_eq!(
            in_callback(|session| session.capture.event(12, 102, Kind::Showing)),
            Some(())
        );
        assert_eq!(forward(), Some(()));
        assert!(!LOST_LIFETIME.get());

        in_callback(|_| assert!(forward().is_none()));
        assert!(LOST_LIFETIME.get());
        let _ = SESSION.take();
    }
}
