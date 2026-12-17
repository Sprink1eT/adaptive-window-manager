use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::time::Duration;

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_TIMEOUT};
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

use super::{Action, End, Role, Sample, State, Step, Trace, MAX_MS, MAX_STEPS};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_observation::{
    native::NativeObservationApi, worker::WinEventHook, ObservationApi, ObservationConfig,
};
use crate::window_snapshot::{
    read_window_identity, verify_window_identity, WindowIdentity, WindowState,
};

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
    if !scope.alive() || has_existing_window(scope.tid) || stop() {
        return Err(ScopeUnverified);
    }

    let started = NativeObservationApi.tick_ms();
    let mut capture = Session {
        scope,
        started,
        deadline: started + u64::from(limit),
        input: NativeObservationApi
            .last_input_tick()
            .ok_or(EvidenceUnavailable)?,
        stopped: Cell::new(false),
        evidence_gap: false,
        window: None,
        steps: Vec::new(),
    };
    if capture.takeover(&stop) {
        return Err(ScopeUnverified);
    }
    ready()?;
    let end = capture.run(stop)?;
    if !hook.unhook() {
        return Err(ListenerUnavailable);
    }
    Ok(Trace {
        version: 1,
        end,
        evidence_gap: capture.evidence_gap,
        steps: capture.steps,
    })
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

fn has_existing_window(tid: u32) -> bool {
    unsafe extern "system" fn seen(_: HWND, param: LPARAM) -> BOOL {
        unsafe { *(param.0 as *mut bool) = true };
        BOOL(0)
    }
    let mut found = false;
    unsafe {
        let _ = EnumThreadWindows(
            tid,
            Some(seen),
            LPARAM(std::ptr::from_mut(&mut found) as isize),
        );
    };
    found
}

#[derive(Clone, Copy)]
struct Event {
    hwnd: HWND,
    action: Action,
    tid: u32,
    tick: u32,
}

#[derive(Default)]
struct EventQueue {
    events: VecDeque<Event>,
    overflow: bool,
}

thread_local! {
    static EVENTS: RefCell<Option<EventQueue>> = const { RefCell::new(None) };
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
            Ok(QueueGuard)
        })
    }

    fn take() -> Result<VecDeque<Event>, CaptureError> {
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

struct Session<'a> {
    scope: Scope<'a>,
    started: u64,
    deadline: u64,
    input: u32,
    stopped: Cell<bool>,
    evidence_gap: bool,
    window: Option<WindowIdentity>,
    steps: Vec<Step>,
}

impl Session<'_> {
    fn takeover(&self, stop: &impl Fn() -> bool) -> bool {
        if !self.stopped.get() {
            self.stopped
                .set(stop() || input_changed(self.input, NativeObservationApi.last_input_tick()));
        }
        self.stopped.get()
    }

    fn run(&mut self, stop: impl Fn() -> bool) -> Result<End, CaptureError> {
        loop {
            if self.takeover(&stop) {
                return Ok(End::UserTakeover);
            }
            if !self.scope.alive() {
                return Ok(End::LifecycleUnverified);
            }
            if NativeObservationApi.tick_ms() >= self.deadline {
                return Ok(End::TimeLimit);
            }
            pump()?;
            let events = EventQueue::take()?;
            let (ended, ambiguous) =
                batch_lifecycle(&events, self.window.map(|window| window.hwnd()));
            if ended {
                return Ok(End::LifecycleUnverified);
            }
            self.evidence_gap |= ambiguous;
            for event in events {
                if self.takeover(&stop) {
                    return Ok(End::UserTakeover);
                }
                if NativeObservationApi.tick_ms() >= self.deadline {
                    return Ok(End::TimeLimit);
                }
                if !self.on_event(event, &stop)? {
                    return Ok(End::LifecycleUnverified);
                }
            }
            if self.takeover(&stop) {
                return Ok(End::UserTakeover);
            }
            if NativeObservationApi.tick_ms() >= self.deadline {
                return Ok(End::TimeLimit);
            }
            if let Some(identity) = self.window {
                self.push(Action::Poll, None, identity, &stop)?;
            }
            if self.stopped.get() {
                return Ok(End::UserTakeover);
            }
            std::thread::sleep(Duration::from_millis(32));
        }
    }

    fn on_event(&mut self, event: Event, stop: &impl Fn() -> bool) -> Result<bool, CaptureError> {
        use Action::*;
        if event.tid != self.scope.tid {
            return Err(CaptureError::ScopeUnverified);
        }
        if let Some(identity) = self.window {
            if event.hwnd == identity.hwnd() {
                // 同槽重建或槽位已失效时不能把旧事件归给当前窗口。
                if matches!(event.action, Create | Destroy) {
                    return Ok(false);
                }
                self.push(event.action, Some(event.tick), identity, stop)?;
                return Ok(true);
            }
        }
        if matches!(event.action, Destroy) {
            return Ok(true);
        }
        let root = unsafe { GetAncestor(event.hwnd, GA_ROOT) };
        if !root.0.is_null() && root != event.hwnd {
            return Ok(true);
        }
        if self.window.is_some() || !matches!(event.action, Create) {
            return Ok(false);
        }
        let identity = self.scope.verify(event.hwnd)?;
        self.push(Create, Some(event.tick), identity, stop)?;
        self.window = Some(identity);
        Ok(true)
    }

    fn push(
        &mut self,
        action: Action,
        event_tick: Option<u32>,
        identity: WindowIdentity,
        stop: &impl Fn() -> bool,
    ) -> Result<(), CaptureError> {
        use CaptureError::*;
        if self.steps.len() >= MAX_STEPS {
            return Err(EvidenceUnavailable);
        }
        let sample = self.sample(identity)?;
        if self.takeover(stop) {
            return Ok(());
        }
        self.evidence_gap |= matches!(action, Action::Show) && !sample.visible
            || matches!(action, Action::Hide) && sample.visible;
        let now = NativeObservationApi.tick_ms();
        if now >= self.deadline {
            self.evidence_gap = true;
            return Ok(());
        }
        let at_ms = u32::try_from(now - self.started).map_err(|_| EvidenceUnavailable)?;
        if at_ms > MAX_MS {
            return Err(EvidenceUnavailable);
        }
        let event_ms = event_tick
            .map(|tick| {
                at_ms
                    .checked_sub((now as u32).wrapping_sub(tick))
                    .ok_or(EvidenceUnavailable)
            })
            .transpose()?;
        self.steps.push(Step {
            action,
            at_ms,
            event_ms,
            generation: 1,
            sample: Some(sample),
        });
        Ok(())
    }

    fn sample(&self, identity: WindowIdentity) -> Result<Sample, CaptureError> {
        use CaptureError::*;
        let hwnd = identity.hwnd();
        if self.scope.verify(hwnd)? != identity {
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
            || self.scope.verify(hwnd)? != identity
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
            input_ms: relative_input(self.started, self.input),
        })
    }
}

fn input_changed(baseline: u32, current: Option<u32>) -> bool {
    current != Some(baseline)
}

fn relative_input(started: u64, input: u32) -> Option<i32> {
    let age = i32::try_from((started as u32).wrapping_sub(input)).ok()?;
    // 超过产品静默阈值的精确时距不会影响本段判断，保留类别所需的边界值。
    Some(-age.min(ObservationConfig::default().typing_idle_ms as i32))
}

fn batch_lifecycle(events: &VecDeque<Event>, bound: Option<HWND>) -> (bool, bool) {
    let created: HashSet<_> = events
        .iter()
        .filter(|event| matches!(event.action, Action::Create))
        .map(|event| event.hwnd.0)
        .collect();
    let mut visibility = HashSet::new();
    let mut ambiguous = false;
    for event in events {
        let seen_here = created.contains(&event.hwnd.0);
        let bound_here = bound == Some(event.hwnd);
        match event.action {
            // 同批旧事件的实例已经无法核实。
            Action::Destroy if bound_here || seen_here => return (true, true),
            Action::Show | Action::Hide if seen_here || bound_here => {
                // 多次通知后才取得快照，无法证明每个通知瞬间的可见状态。
                ambiguous |= seen_here || !visibility.insert(event.hwnd.0);
            }
            _ => {}
        }
    }
    (false, ambiguous)
}

#[cfg(test)]
mod tests;
