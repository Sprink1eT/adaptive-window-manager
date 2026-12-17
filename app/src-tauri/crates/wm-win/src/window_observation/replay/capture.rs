use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::time::Duration;

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    GetLastError, SetLastError, BOOL, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_TIMEOUT,
};
use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
use windows::Win32::System::Threading::{
    GetProcessId, GetProcessIdOfThread, GetProcessInformation, GetThreadId,
    ProcessProtectionLevelInfo, WaitForSingleObject, PROCESS_PROTECTION_LEVEL_INFORMATION,
    PROTECTION_LEVEL_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetAncestor, GetWindowThreadProcessId, PeekMessageW, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, GA_ROOT, MSG, PM_REMOVE, WM_QUIT,
};

mod control;

use super::{Action, End, Role, Sample, State, Step, Trace, MAX_MS, MAX_STEPS};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_observation::{
    native::NativeObservationApi, worker::WinEventHook, ObservationApi,
};
use crate::window_snapshot::{
    read_window_identity, verify_window_identity, WindowIdentity, WindowState,
};
use control::{record_armed, with_checked_unhook, Event, Source};

/// 调用方必须来自本轮专用目标的创建者，保留直接创建时取得的进程与 GUI 线程句柄。
/// 包全名由已核实的测试清单提供。应用隐私名单使用当前产品配置。
pub struct CaptureTarget<'a> {
    pub process: BorrowedHandle<'a>,
    pub gui_thread: BorrowedHandle<'a>,
    pub package_full_name: &'a str,
    pub local_only_apps: &'a [String],
}

#[derive(Debug, PartialEq, Eq)]
pub enum CaptureError {
    ScopeUnverified,
    ListenerUnavailable,
    EvidenceUnavailable,
}

/// 在专用验收线程监听一个 PID/TID 的第一代独立顶层窗。
/// 调用方在本函数前准备全新暂停目标，在 ready 中放行。此入口只读，回传脱敏内存轨迹。
/// 调用方另行负责持锁、停止信号、目标退出及本机文件存放。
pub fn record(
    target: CaptureTarget<'_>,
    duration: Duration,
    ready: impl FnOnce() -> Result<(), CaptureError> + Send,
    stop: impl Fn() -> bool + Send,
) -> Result<Trace, CaptureError> {
    std::thread::scope(|scope| {
        scope
            .spawn(move || record_on_thread(target, duration, ready, stop))
            .join()
            .map_err(|_| CaptureError::ListenerUnavailable)?
    })
}

fn record_on_thread(
    target: CaptureTarget<'_>,
    duration: Duration,
    ready: impl FnOnce() -> Result<(), CaptureError>,
    stop: impl Fn() -> bool,
) -> Result<Trace, CaptureError> {
    use CaptureError::*;
    let limit = u32::try_from(duration.as_millis()).map_err(|_| ScopeUnverified)?;
    if limit == 0
        || limit > MAX_MS
        || stop()
        || crate::current_thread_dpi_awareness() != crate::DpiAwarenessLevel::PerMonitorAwareV2
    {
        return Err(ScopeUnverified);
    }
    let input = NativeObservationApi
        .last_input_tick()
        .ok_or(EvidenceUnavailable)?;
    let scope = Scope::bind(target)?;
    let _events = EventQueue::start()?;
    // PeekMessage 在安装前初始化独立验收线程的消息队列。
    pump()?;
    let mut hook = WinEventHook::install_scoped(
        EVENT_OBJECT_CREATE,
        EVENT_OBJECT_HIDE,
        scope.pid,
        scope.tid,
        event_proc,
    )
    .map_err(|_| ListenerUnavailable)?;
    with_checked_unhook(
        || record_armed(scope, limit, input, ready, stop),
        || hook.unhook(),
    )
}

struct Scope<'a> {
    target: CaptureTarget<'a>,
    pid: u32,
    tid: u32,
}

fn handle(value: BorrowedHandle<'_>) -> HANDLE {
    HANDLE(value.as_raw_handle())
}

impl<'a> Scope<'a> {
    fn bind(target: CaptureTarget<'a>) -> Result<Self, CaptureError> {
        let process = handle(target.process);
        let thread = handle(target.gui_thread);
        let pid = unsafe { GetProcessId(process) };
        let tid = unsafe { GetThreadId(thread) };
        let scope = Self { target, pid, tid };
        if pid == 0
            || tid == 0
            || unsafe { GetProcessIdOfThread(thread) } != pid
            || !scope.alive()
            || !scope.package_allowed()
        {
            return Err(CaptureError::ScopeUnverified);
        }
        Ok(scope)
    }

    fn alive(&self) -> bool {
        unsafe {
            WaitForSingleObject(handle(self.target.process), 0) == WAIT_TIMEOUT
                && WaitForSingleObject(handle(self.target.gui_thread), 0) == WAIT_TIMEOUT
        }
    }

    fn package_allowed(&self) -> bool {
        let process = handle(self.target.process);
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let result = unsafe { GetPackageFullName(process, &mut len, PWSTR(name.as_mut_ptr())) };
        let expected = self.target.package_full_name;
        if result != ERROR_SUCCESS
            || expected.is_empty()
            || len < 2
            || name
                .get(..len as usize)
                .is_none_or(|units| !units.iter().copied().eq(expected.encode_utf16().chain([0])))
        {
            return false;
        }
        let mut protection = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
        unsafe {
            GetProcessInformation(
                process,
                ProcessProtectionLevelInfo,
                std::ptr::from_mut(&mut protection).cast(),
                size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32,
            )
        }
        .is_ok()
            && protection.ProtectionLevel == PROTECTION_LEVEL_NONE
    }

    fn verify(&self, hwnd: HWND) -> Result<WindowIdentity, CaptureError> {
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        require_scope((pid, tid), (self.pid, self.tid), || {
            if !self.alive() || !self.package_allowed() {
                return None;
            }
            let identity = read_window_identity(hwnd).ok()?;
            let api = NativeObservationApi;
            (identity.pid() == self.pid
                && ordinary_privacy(api.privacy_verdict(
                    hwnd,
                    &identity,
                    self.target.local_only_apps,
                ))
                && api.independent_top_level(hwnd, &identity) == Some(true)
                && matches!(api.elevation(hwnd, &identity), Ok(ElevationCheck::Writable)))
            .then_some(identity)
        })
    }
}

fn ordinary_privacy(verdict: PrivacyCheckVerdict) -> bool {
    verdict == PrivacyCheckVerdict::Allowed
}

fn require_scope<T>(
    owner: (u32, u32),
    expected: (u32, u32),
    verify: impl FnOnce() -> Option<T>,
) -> Result<T, CaptureError> {
    if owner != expected {
        return Err(CaptureError::ScopeUnverified);
    }
    verify().ok_or(CaptureError::ScopeUnverified)
}

fn empty_window_baseline(tid: u32) -> bool {
    unsafe extern "system" fn seen(_: HWND, param: LPARAM) -> BOOL {
        unsafe { *(param.0 as *mut bool) = true };
        BOOL(0)
    }
    let mut found = false;
    let (result, error) = unsafe {
        SetLastError(ERROR_SUCCESS);
        let result = EnumThreadWindows(
            tid,
            Some(seen),
            LPARAM(std::ptr::from_mut(&mut found) as isize),
        );
        (result, GetLastError())
    };
    // FALSE 也表示没有窗口，只能作为受控暂停与活句柄之外的交叉检查。
    !found && !result.as_bool() && error == ERROR_SUCCESS
}

#[derive(Default)]
struct EventQueue {
    events: VecDeque<Event>,
    overflow: bool,
}

thread_local! {
    static EVENTS: RefCell<Option<EventQueue>> = const { RefCell::new(None) };
    static CALLBACK_FAILED: Cell<bool> = const { Cell::new(false) };
}

#[must_use]
struct QueueGuard;

impl Drop for QueueGuard {
    fn drop(&mut self) {
        EVENTS.with(|events| events.replace(None));
    }
}

impl EventQueue {
    fn start() -> Result<QueueGuard, CaptureError> {
        EVENTS.with(|state| {
            let mut state = state.borrow_mut();
            if state.is_some() {
                return Err(CaptureError::ListenerUnavailable);
            }
            *state = Some(Self::default());
            CALLBACK_FAILED.with(|failed| failed.set(false));
            Ok(QueueGuard)
        })
    }

    fn take() -> Result<VecDeque<Event>, CaptureError> {
        if CALLBACK_FAILED.with(Cell::get) {
            return Err(CaptureError::ListenerUnavailable);
        }
        EVENTS.with(|state| {
            let mut state = state.borrow_mut();
            let queue = state.as_mut().ok_or(CaptureError::ListenerUnavailable)?;
            if queue.overflow {
                return Err(CaptureError::EvidenceUnavailable);
            }
            Ok(std::mem::take(&mut queue.events))
        })
    }
}

unsafe extern "system" fn event_proc(
    _: *mut c_void,
    event: u32,
    hwnd: *mut c_void,
    object: i32,
    child: i32,
    tid: u32,
    tick: u32,
) {
    if std::panic::catch_unwind(|| enqueue_event(event, hwnd, object, child, tid, tick)).is_err() {
        CALLBACK_FAILED.with(|failed| failed.set(true));
    }
}

fn enqueue_event(event: u32, hwnd: *mut c_void, object: i32, child: i32, tid: u32, tick: u32) {
    if hwnd.is_null() || object != 0 || child != 0 {
        return;
    }
    let action = match event {
        EVENT_OBJECT_CREATE => Action::Create,
        EVENT_OBJECT_SHOW => Action::Show,
        EVENT_OBJECT_HIDE => Action::Hide,
        EVENT_OBJECT_DESTROY => Action::Destroy,
        _ => return,
    };
    let hwnd = HWND(hwnd);
    if !matches!(action, Action::Destroy) {
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        if !root.0.is_null() && root != hwnd {
            return;
        }
    }
    EVENTS.with(|state| {
        if let Some(queue) = state.borrow_mut().as_mut() {
            if queue.events.len() == MAX_STEPS {
                queue.overflow = true;
            } else {
                queue.events.push_back(Event {
                    hwnd,
                    action,
                    tid,
                    tick,
                });
            }
        }
    });
}

fn pump() -> Result<(), CaptureError> {
    let mut msg = MSG::default();
    // 此线程没有窗口和外部消息处理器。只泵出上下文 WinEvent，不分发任意窗口消息。
    for _ in 0..MAX_STEPS {
        if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            return Ok(());
        }
        if msg.message == WM_QUIT {
            break;
        }
    }
    Err(CaptureError::ListenerUnavailable)
}

impl Source for Scope<'_> {
    fn alive(&self) -> bool {
        self.alive()
    }

    fn preflight(&self) -> bool {
        self.package_allowed()
            && ordinary_privacy(crate::process_privacy::query_pinned_process_privacy(
                handle(self.target.process),
                self.target.local_only_apps,
            ))
            && matches!(
                crate::elevation::check_process_elevation(self.pid),
                ElevationCheck::Writable
            )
    }

    fn empty_baseline(&self) -> bool {
        empty_window_baseline(self.tid)
    }

    fn now(&self) -> u64 {
        NativeObservationApi.tick_ms()
    }

    fn input(&self) -> Option<u32> {
        NativeObservationApi.last_input_tick()
    }

    fn events(&self) -> Result<VecDeque<Event>, CaptureError> {
        pump()?;
        EventQueue::take()
    }

    fn wait(&self, max_ms: u32) -> Result<(), CaptureError> {
        use windows::Win32::Foundation::WAIT_FAILED;
        use windows::Win32::UI::WindowsAndMessaging::{
            MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
        };
        let result =
            unsafe { MsgWaitForMultipleObjectsEx(None, max_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if result == WAIT_FAILED {
            return Err(CaptureError::ListenerUnavailable);
        }
        Ok(())
    }

    fn tid(&self) -> u32 {
        self.tid
    }

    fn is_proven_auxiliary(&self, hwnd: HWND) -> bool {
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != self.pid || tid != self.tid || !self.alive() {
            return false;
        }
        let Ok(identity) = read_window_identity(hwnd) else {
            return false;
        };
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        !root.0.is_null()
            && (root != hwnd || crate::auto_fit_target::query(hwnd) == Some(false))
            && identity.pid() == self.pid
            && verify_window_identity(hwnd, &identity).is_ok()
            && self.alive()
    }

    fn verify(&self, hwnd: HWND) -> Result<WindowIdentity, CaptureError> {
        self.verify(hwnd)
    }

    fn sample(&self, identity: WindowIdentity) -> Result<Sample, CaptureError> {
        use CaptureError::*;
        let hwnd = identity.hwnd();
        if self.verify(hwnd)? != identity {
            return Err(ScopeUnverified);
        }
        let api = NativeObservationApi;
        let snapshot = api.snapshot(hwnd).map_err(|_| EvidenceUnavailable)?;
        let visible = api.is_visible(hwnd);
        let cloaked = api.is_cloaked(hwnd).ok_or(EvidenceUnavailable)?;
        let gui = api.gui_signals(hwnd).ok_or(EvidenceUnavailable)?;
        // 产品观察还依赖可核实的应用键。只核实存在，不保留此键。
        if snapshot.identity != identity
            || api.app_key(hwnd, &identity).is_none()
            || self.verify(hwnd)? != identity
            || verify_window_identity(hwnd, &identity).is_err()
        {
            return Err(ScopeUnverified);
        }
        Ok(Sample {
            role: Role::Independent,
            state: match snapshot.state {
                WindowState::Normal => State::Normal,
                WindowState::Minimized => State::Minimized,
                WindowState::Maximized => State::Maximized,
            },
            visible,
            cloaked,
            focused: gui.focused,
            caret: gui.caret_visible,
            moving: gui.in_move_size,
            input_ms: None,
        })
    }
}

#[cfg(test)]
mod tests;
