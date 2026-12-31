//! 状态机 Fake 后端测试：种子基线、新窗归类、销毁重建、手动周期、
//! 程序性写入、等待期交互与各门禁失败关闭，全部离线覆盖。
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWNORMAL};
use wm_core::frame_geometry::{FrameMargins, Rect};

use super::core::ObservationCore;
use super::types::{
    GuiSignals, ObservationApi, ObservationEvent, ObservationSkipReason, WinEventKind,
};
use super::{app_key_from_executable_path, AppKey, ObservationConfig};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_snapshot::{
    FrameBounds, FrameSource, SnapshotError, WindowFrame, WindowIdentity, WindowPlacement,
    WindowSnapshot, WindowState,
};

pub(super) const H1: HWND = HWND(std::ptr::without_provenance_mut(1));
pub(super) const H2: HWND = HWND(std::ptr::without_provenance_mut(2));
pub(super) const R1: Rect = Rect {
    x: 100,
    y: 100,
    width: 800,
    height: 600,
};
pub(super) const R2: Rect = Rect {
    x: 160,
    y: 140,
    width: 880,
    height: 640,
};
pub(super) const R3: Rect = Rect {
    x: 220,
    y: 180,
    width: 760,
    height: 540,
};

pub(super) const fn rect_of(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

pub(super) fn snap(hwnd: HWND, pid: u32, creation: u64, show_cmd: i32, r: Rect) -> WindowSnapshot {
    let raw = hwnd.0 as usize;
    let state = match show_cmd {
        x if x == SW_SHOWMINIMIZED.0 => WindowState::Minimized,
        x if x == SW_SHOWMAXIMIZED.0 => WindowState::Maximized,
        _ => WindowState::Normal,
    };
    let frame = if state == WindowState::Minimized {
        WindowFrame::Minimized {
            raw_outer_edges: [r.x, r.y, r.x + r.width, r.y + r.height],
        }
    } else {
        WindowFrame::Current(FrameBounds {
            outer: r,
            visible: r,
            source: FrameSource::Dwm,
            margins: FrameMargins {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        })
    };
    WindowSnapshot {
        identity: WindowIdentity::for_test(raw, pid, 77, creation),
        placement: WindowPlacement {
            flags: 0,
            show_cmd: show_cmd as u32,
            min_pos: [-1, -1],
            max_pos: [-1, -1],
            normal_rect: [r.x, r.y, r.x + r.width, r.y + r.height],
        },
        state,
        frame,
    }
}

type RoleSample = (Option<u32>, Option<isize>);

#[derive(Default)]
pub(super) struct Fake {
    pub(super) roles: RefCell<HashMap<usize, RoleSample>>,
    pub(super) queues: RefCell<HashMap<usize, VecDeque<Result<WindowSnapshot, SnapshotError>>>>,
    pub(super) defaults: RefCell<HashMap<usize, WindowSnapshot>>,
    pub(super) pids: RefCell<HashMap<usize, u32>>,
    pub(super) privacy: RefCell<HashMap<usize, VecDeque<PrivacyCheckVerdict>>>,
    pub(super) app_keys: RefCell<HashMap<usize, VecDeque<Option<AppKey>>>>,
    pub(super) elevations: RefCell<HashMap<usize, VecDeque<Result<ElevationCheck, SnapshotError>>>>,
    pub(super) guis: RefCell<HashMap<usize, VecDeque<Option<GuiSignals>>>>,
    pub(super) visible: RefCell<HashMap<usize, bool>>,
    pub(super) cloaked: Cell<Option<bool>>,
    pub(super) input_samples: RefCell<VecDeque<Option<u32>>>,
    pub(super) tick: Cell<u64>,
    pub(super) last_input: Cell<Option<u32>>,
    pub(super) top: RefCell<Vec<HWND>>,
    pub(super) monitor: RefCell<Option<crate::monitor::MonitorInfo>>,
    pub(super) drag_target: Cell<HWND>,
    pub(super) monitor_reads: Cell<u32>,
    pub(super) work_area_override: Cell<Option<Option<Rect>>>,
}

impl Fake {
    pub(super) fn new() -> Self {
        Self {
            cloaked: Cell::new(Some(false)),
            tick: Cell::new(100_000),
            last_input: Cell::new(Some(1_000)),
            ..Self::default()
        }
    }

    fn raw(hwnd: HWND) -> usize {
        hwnd.0 as usize
    }

    pub(super) fn set_default(&self, hwnd: HWND, snapshot: WindowSnapshot) {
        self.defaults.borrow_mut().insert(Self::raw(hwnd), snapshot);
    }

    pub(super) fn queue(&self, hwnd: HWND, item: Result<WindowSnapshot, SnapshotError>) {
        self.queues
            .borrow_mut()
            .entry(Self::raw(hwnd))
            .or_default()
            .push_back(item);
    }

    pub(super) fn set_pid(&self, hwnd: HWND, pid: u32) {
        self.pids.borrow_mut().insert(Self::raw(hwnd), pid);
    }

    pub(super) fn defaults_for(&self, hwnd: HWND, pid: u32, creation: u64, r: Rect) {
        self.set_default(hwnd, snap(hwnd, pid, creation, SW_SHOWNORMAL.0, r));
        self.set_pid(hwnd, pid);
    }

    pub(super) fn queue_privacy(&self, hwnd: HWND, verdict: PrivacyCheckVerdict) {
        self.privacy
            .borrow_mut()
            .entry(Self::raw(hwnd))
            .or_default()
            .push_back(verdict);
    }

    pub(super) fn queue_app_key(&self, hwnd: HWND, key: Option<AppKey>) {
        self.app_keys
            .borrow_mut()
            .entry(Self::raw(hwnd))
            .or_default()
            .push_back(key);
    }

    pub(super) fn queue_elevation(&self, hwnd: HWND, item: Result<ElevationCheck, SnapshotError>) {
        self.elevations
            .borrow_mut()
            .entry(Self::raw(hwnd))
            .or_default()
            .push_back(item);
    }

    pub(super) fn queue_gui(&self, hwnd: HWND, signals: Option<GuiSignals>) {
        self.guis
            .borrow_mut()
            .entry(Self::raw(hwnd))
            .or_default()
            .push_back(signals);
    }

    pub(super) fn set_visible(&self, hwnd: HWND, visible: bool) {
        self.visible.borrow_mut().insert(Self::raw(hwnd), visible);
    }
}

impl ObservationApi for Fake {
    fn independent_top_level(&self, hwnd: HWND, _: &WindowIdentity) -> Option<bool> {
        let (style, owner) = self
            .roles
            .borrow()
            .get(&Self::raw(hwnd))
            .copied()
            .unwrap_or((Some(0), Some(0)));
        crate::auto_fit_target::independent(style, owner)
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        if let Some(item) = self
            .queues
            .borrow_mut()
            .get_mut(&Self::raw(hwnd))
            .and_then(VecDeque::pop_front)
        {
            return item;
        }
        self.defaults
            .borrow()
            .get(&Self::raw(hwnd))
            .cloned()
            .ok_or(SnapshotError::WindowGone)
    }

    fn owner_pid(&self, hwnd: HWND) -> u32 {
        self.pids
            .borrow()
            .get(&Self::raw(hwnd))
            .copied()
            .unwrap_or(0)
    }

    fn privacy_verdict(
        &self,
        hwnd: HWND,
        _identity: &WindowIdentity,
        _apps: &[String],
    ) -> PrivacyCheckVerdict {
        self.privacy
            .borrow_mut()
            .get_mut(&Self::raw(hwnd))
            .and_then(VecDeque::pop_front)
            .unwrap_or(PrivacyCheckVerdict::Allowed)
    }

    fn app_key(&self, hwnd: HWND, _identity: &WindowIdentity) -> Option<AppKey> {
        if let Some(item) = self
            .app_keys
            .borrow_mut()
            .get_mut(&Self::raw(hwnd))
            .and_then(VecDeque::pop_front)
        {
            return item;
        }
        Some(AppKey {
            text: format!("app_{:032x}", Self::raw(hwnd)),
            legacy: None,
        })
    }

    fn elevation(
        &self,
        hwnd: HWND,
        _identity: &WindowIdentity,
    ) -> Result<ElevationCheck, SnapshotError> {
        self.elevations
            .borrow_mut()
            .get_mut(&Self::raw(hwnd))
            .and_then(VecDeque::pop_front)
            .unwrap_or(Ok(ElevationCheck::Writable))
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        self.visible
            .borrow()
            .get(&Self::raw(hwnd))
            .copied()
            .unwrap_or(true)
    }

    fn is_cloaked(&self, _hwnd: HWND) -> Option<bool> {
        self.cloaked.replace(Some(false))
    }

    fn work_area(&self, _hwnd: HWND, _identity: &WindowIdentity) -> Option<Rect> {
        self.work_area_override
            .get()
            .unwrap_or(Some(rect_of(0, 0, 1920, 1040)))
    }

    fn is_manual_drag_target(&self, hwnd: HWND) -> bool {
        self.gui_signals(hwnd).is_some_and(|gui| gui.in_move_size) && self.drag_target.get() == hwnd
    }

    fn manual_monitor(&self, _: HWND, _: &WindowIdentity) -> Option<crate::monitor::MonitorInfo> {
        self.monitor_reads.set(self.monitor_reads.get() + 1);
        self.monitor.borrow().clone()
    }

    fn last_input_tick(&self) -> Option<u32> {
        self.input_samples
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| self.last_input.get())
    }

    fn tick_ms(&self) -> u64 {
        self.tick.get()
    }

    fn gui_signals(&self, hwnd: HWND) -> Option<GuiSignals> {
        if let Some(item) = self
            .guis
            .borrow_mut()
            .get_mut(&Self::raw(hwnd))
            .and_then(VecDeque::pop_front)
        {
            return item;
        }
        Some(GuiSignals {
            in_move_size: false,
            focused: false,
            caret_visible: false,
        })
    }

    fn top_level_windows(&self) -> Vec<HWND> {
        self.top.borrow().clone()
    }
}

/// 一次门禁失败用例的 Fake 前置布置函数类型。
pub(super) type GateCaseSetup = Box<dyn Fn(&Fake)>;

pub(super) fn core_with(fake: Fake) -> ObservationCore<Fake> {
    ObservationCore::new(ObservationConfig::default(), fake)
}

pub(super) fn first_new(events: &[ObservationEvent]) -> super::ObservedWindow {
    match &events[0] {
        ObservationEvent::NewWindowAppeared { window, .. } => *window,
        other => panic!("预期 NewWindowAppeared，实际: {other:?}"),
    }
}

pub(super) fn skip_reason(events: &[ObservationEvent]) -> ObservationSkipReason {
    match &events[0] {
        ObservationEvent::Skipped { reason, .. } => *reason,
        other => panic!("预期 Skipped，实际: {other:?}"),
    }
}

#[test]
fn app_key_normalization_is_stable_but_distinguishes_directories() {
    let key = app_key_from_executable_path(r"C:\Apps\Tool\tool.exe").expect("完整路径应成键");
    let variant = app_key_from_executable_path(r"\\?\c:/apps/tool/./sub/../tool.exe")
        .expect("归一变体应成键");
    assert_eq!(key, variant, "大小写/斜杠/前缀/点段差异必须归一");
    assert_eq!(key.as_str().len(), 36);
    assert!(key.as_str().starts_with("app_"));
    assert!(key.as_str()[4..].chars().all(|c| c.is_ascii_hexdigit()));
    let other_dir = app_key_from_executable_path(r"D:\Apps\Tool\tool.exe").expect("应成键");
    assert_ne!(key, other_dir, "同名不同目录程序必须可区分");
    assert_ne!(key.app_id(), other_dir.app_id());
    assert_ne!(key.app_id().raw(), 0);
    assert_eq!(
        app_key_from_executable_path("tool.exe"),
        None,
        "裸文件名拒判"
    );
    assert_eq!(app_key_from_executable_path(""), None);
    assert_eq!(
        app_key_from_executable_path(r"C:\Apps\Tool\"),
        None,
        "目录路径拒判"
    );
}

#[test]
fn seed_existing_windows_are_never_reported_as_new() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.top.borrow_mut().push(H1);
    let mut core = core_with(fake);
    core.seed_baseline();
    let created = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(
        skip_reason(&created),
        ObservationSkipReason::ExistingAtStartup
    );
    assert!(core.handle_win_event(WinEventKind::Hidden, H1).is_empty());
    let reshown = core.handle_win_event(WinEventKind::Shown, H1);
    assert_eq!(
        skip_reason(&reshown),
        ObservationSkipReason::ReshownExistingWindow
    );
}

#[test]
fn completed_move_preserves_the_start_clock() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api.tick.set(120_000);
    core.handle_win_event(WinEventKind::MoveSizeStart, H1);
    core.api.defaults_for(H1, 10, 100, R2);
    core.api.tick.set(125_000);
    assert!(matches!(
        core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
            .as_slice(),
        [ObservationEvent::ManualMoveSizeEnded {
            started_at_ms: 120_000,
            ended_at_ms: 125_000,
            ..
        }]
    ));
}

fn timed_move(now: u64, stamp: u32, mark: Option<bool>) -> Vec<ObservationEvent> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
    };

    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    core.api.tick.set(4_000);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api.tick.set(5_000);
    if let Some(auto) = mark {
        if auto {
            let (pending, cancelled) = super::PendingFitWriteMark::new();
            assert!(core.mark_if_idle(&window, cancelled));
            pending.keep();
        } else {
            assert!(core.mark_programmatic_write(&window));
        }
    }
    core.api.tick.set(now);
    core.timed_event(EVENT_SYSTEM_MOVESIZESTART, H1, 0, 0, stamp);
    core.api.defaults_for(H1, 10, 100, R2);
    core.timed_event(EVENT_SYSTEM_MOVESIZEEND, H1, 0, 0, now as u32)
}

#[test]
fn delayed_start_uses_event_clock_for_both_marks_and_runtime_cutoff() {
    for mark in [Some(false), Some(true)] {
        for stamp in [4_999, 6_200] {
            assert!(
                matches!(
                    timed_move(7_000, stamp, mark).as_slice(),
                    [ObservationEvent::GeometryChanged {
                        source: wm_core::auto_fit_policy::GeometrySource::Unknown,
                        ..
                    }]
                ),
                "mark={mark:?}, stamp={stamp}"
            );
        }
        assert!(matches!(
            timed_move(7_000, 6_201, mark).as_slice(),
            [ObservationEvent::ManualMoveSizeEnded {
                started_at_ms: 6_201,
                ..
            }]
        ));
    }
    assert!(matches!(
        timed_move(7_000, 4_999, None).as_slice(),
        [ObservationEvent::ManualMoveSizeEnded {
            started_at_ms: 4_999,
            ..
        }]
    ));
}

#[test]
fn start_clock_wraps_and_untrusted_stamps_never_become_manual() {
    let wrap = 1u64 << 32;
    assert!(
        matches!(timed_move(wrap + 30, u32::MAX - 5, None).as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { started_at_ms, .. }] if *started_at_ms == wrap - 6)
    );
    for (now, stamp) in [
        (7_000, 0),
        (7_000, 7_001),
        (wrap + 30, 31),
        (wrap + 30, 30 + (1u32 << 31)),
    ] {
        assert!(!timed_move(now, stamp, None)
            .iter()
            .any(|event| matches!(event, ObservationEvent::ManualMoveSizeEnded { .. })));
    }
}

#[test]
fn timed_start_honors_object_child_and_process_filters() {
    use windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_MOVESIZESTART;
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.config.watched_process_id = 10;
    for (object, child, pid) in [(-4, 0, 10), (0, 1, 10), (0, 0, 11)] {
        core.api.set_pid(H1, pid);
        core.timed_event(EVENT_SYSTEM_MOVESIZESTART, H1, object, child, 99_999);
        assert!(!core.tracked_cloned(H1).unwrap().in_move_size);
    }
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn timed_event(
        &mut self,
        event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
        stamp: u32,
    ) -> Vec<ObservationEvent> {
        self.dispatch_timed(event, hwnd, object, child, stamp).0
    }
}

#[test]
fn denied_first_read_cannot_be_retried_until_destroyed() {
    for first in [None, Some(WinEventKind::Created), Some(WinEventKind::Shown)] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        if first.is_none() {
            fake.top.borrow_mut().push(H1);
        }
        fake.queue(H1, Err(SnapshotError::AccessDenied { api: "observation" }));
        let mut core = core_with(fake);
        core.seed_baseline();
        if let Some(kind) = first {
            let denied = core.handle_win_event(kind, H1);
            assert_eq!(
                skip_reason(&denied),
                ObservationSkipReason::IdentityUnverifiable
            );
        }
        for kind in [WinEventKind::Created, WinEventKind::Shown] {
            assert_eq!(
                skip_reason(&core.handle_win_event(kind, H1)),
                ObservationSkipReason::ExistingAtStartup
            );
        }
        core.handle_win_event(WinEventKind::Destroyed, H1);
        core.api.defaults_for(H1, 20, 200, R2);
        first_new(&core.handle_win_event(WinEventKind::Created, H1));
    }
}

#[test]
fn rejected_replacement_retires_old_token_and_blocks_late_create() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let old = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    // 漏掉销毁，另一进程复用了句柄，第一次 CREATE 又因保护无法读取。
    core.api.defaults_for(H1, 10, 999, R2);
    core.api
        .queue(H1, Err(SnapshotError::AccessDenied { api: "observation" }));
    let events = core.handle_win_event(WinEventKind::Created, H1);
    assert!(
        matches!(events.first(), Some(ObservationEvent::WindowDestroyed {window}) if *window == old)
    );
    assert!(!core.mark_programmatic_write(&old));
    for kind in [WinEventKind::Shown, WinEventKind::Created] {
        assert_eq!(
            skip_reason(&core.handle_win_event(kind, H1)),
            ObservationSkipReason::ExistingAtStartup
        );
    }
    core.handle_win_event(WinEventKind::Destroyed, H1);
    core.api.defaults_for(H1, 11, 1000, R1);
    let fresh = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert_ne!(fresh, old);
}
