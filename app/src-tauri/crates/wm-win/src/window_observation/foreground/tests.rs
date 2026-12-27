use super::*;
use crate::process_privacy::ProcessNameQuery;
use crate::window_snapshot::{FrameBounds, FrameSource, WindowFrame, WindowPlacement, WindowState};
use std::cell::Cell;
use windows::Win32::Foundation::RECT;
use wm_core::frame_geometry::{FrameMargins, Rect};
use wm_core::selection::{Event, Groups, Phase, Selection, Setup};

const POLICY: SelectionPolicy<'static> = SelectionPolicy {
    local_only_apps: &[],
    fullscreen_hint_guaranteed: false,
};

fn hwnd(raw: usize) -> HWND {
    HWND(raw as *mut _)
}

fn snapshot(raw: usize) -> WindowSnapshot {
    let rect = Rect {
        x: -1920,
        y: 0,
        width: 1920,
        height: 1080,
    };
    WindowSnapshot {
        identity: WindowIdentity::for_test(raw, 10, 20, 30),
        placement: WindowPlacement {
            flags: 0,
            show_cmd: 1,
            min_pos: [0; 2],
            max_pos: [0; 2],
            normal_rect: [0; 4],
        },
        state: WindowState::Normal,
        frame: WindowFrame::Current(FrameBounds {
            outer: rect,
            visible: rect,
            source: FrameSource::Dwm,
            margins: FrameMargins {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        }),
    }
}

struct Fake {
    focus: Cell<HWND>,
    current: Cell<Result<WindowSnapshot, SnapshotError>>,
    after: Option<WindowSnapshot>,
    switch: bool,
    verdict: Result<bool, Target>,
    next_verdict: Cell<Option<Result<bool, Target>>>,
}

impl Fake {
    fn new(raw: usize) -> Self {
        Self {
            focus: Cell::new(hwnd(raw)),
            current: Cell::new(Ok(snapshot(raw))),
            after: None,
            switch: false,
            verdict: Ok(false),
            next_verdict: Cell::new(None),
        }
    }
}

impl Reader for Fake {
    fn foreground(&self) -> HWND {
        self.focus.get()
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        let sample = self.current.get()?;
        assert_eq!(sample.identity.hwnd(), hwnd);
        Ok(sample)
    }

    fn inspect(&self, _: &WindowSnapshot, _: SelectionPolicy<'_>) -> Result<bool, Target> {
        if self.switch {
            self.focus.set(hwnd(55));
        }
        if let Some(after) = self.after {
            self.current.set(Ok(after));
        }
        self.next_verdict.take().unwrap_or(self.verdict)
    }
}

fn id(target: Target) -> WindowInstance {
    match target {
        Target::Ordinary(id) | Target::Protected(id) => id,
        _ => panic!("expected verified instance"),
    }
}

#[test]
fn enter_rechecks_background_members_and_preserves_current_privacy_and_order() {
    let mut source = ForegroundSource::default();
    let mut selection = Selection::default();
    let mut groups = Groups::new();
    let mut first = Fake::new(101);
    let mut second = Fake::new(102);
    let one = source.initial_with(&first, POLICY);
    let round = selection
        .start(0, one, Setup::Ready, &groups)
        .changed
        .unwrap()
        .round;
    first.focus.set(hwnd(102));
    second.verdict = Ok(true);
    let two = source.event_with(&second, POLICY).unwrap();
    assert!(matches!(two, Target::Protected(_)));
    selection.apply(round, 10, Event::Foreground(two), &mut groups);
    first.verdict = Ok(true);
    second.verdict = Ok(false);
    let checks = [
        (id(one), source.recheck_with(&first, id(one), POLICY)),
        (id(two), source.recheck_with(&second, id(two), POLICY)),
    ];
    assert!(checks[0].1 == Target::Protected(id(one)));
    assert!(checks[1].1 == Target::Ordinary(id(two)));
    let update = selection.apply(
        round,
        20,
        Event::Enter(&checks.into(), Some(id(two))),
        &mut groups,
    );
    assert_eq!(update.changed.unwrap().phase, Phase::Confirmed);
    assert_eq!(groups.active().len(), 1);
    assert_eq!(groups.active()[0].members, [id(one), id(two)]);
    assert_eq!(groups.active()[0].current, Some(id(two)));
    assert_eq!(id(source.initial_with(&second, POLICY)), id(two));
}

#[test]
fn same_thread_reuse_needs_lifecycle_and_never_inherits_membership() {
    for event in [WinEventKind::Destroyed, WinEventKind::Created] {
        let mut source = ForegroundSource::default();
        let reader = Fake::new(101);
        let one = id(source.initial_with(&reader, POLICY));
        assert_eq!(source.lifecycle(event, hwnd(101), 1, 0), None);
        assert_eq!(source.lifecycle(event, hwnd(101), 0, 1), None);
        assert_eq!(
            source.lifecycle(WinEventKind::Hidden, hwnd(101), 0, 0),
            None
        );
        assert_eq!(id(source.initial_with(&reader, POLICY)), one);
        assert_eq!(source.lifecycle(event, hwnd(101), 0, 0), Some(one));
        let two = id(source.initial_with(&reader, POLICY));
        assert!(two.generation > one.generation);
        assert!(source.recheck_with(&reader, one, POLICY) == Target::Unknown);
        assert_eq!(id(source.recheck_with(&reader, two, POLICY)), two);
    }
}

#[test]
fn replacement_before_or_during_probe_retires_old_instance() {
    for during in [false, true] {
        let mut source = ForegroundSource::default();
        let mut reader = Fake::new(101);
        let one = id(source.initial_with(&reader, POLICY));
        let mut next = snapshot(101);
        next.identity = WindowIdentity::for_test(101, 10, 20, 31);
        if during {
            reader.after = Some(next);
        } else {
            reader.current.set(Ok(next));
        }
        assert!(source.recheck_with(&reader, one, POLICY) == Target::Unknown);
        assert_eq!(source.take_invalidated(), vec![one]);
        assert!(source.take_invalidated().is_empty());
        reader.after = None;
        reader.current.set(Ok(snapshot(101)));
        assert!(source.recheck_with(&reader, one, POLICY) == Target::Unknown);
        assert_ne!(one, id(source.initial_with(&reader, POLICY)));
    }
}

#[test]
fn foreground_switch_and_frame_drift_do_not_register_a_candidate() {
    let mut source = ForegroundSource::default();
    let mut reader = Fake::new(101);
    for changed in [Ok(true), Err(Target::Excluded), Err(Target::Elevated)] {
        reader.next_verdict.set(Some(Ok(false)));
        reader.verdict = changed;
        assert!(source.initial_with(&reader, POLICY) == Target::Unknown);
    }
    reader.verdict = Ok(false);
    reader.switch = true;
    assert!(source.initial_with(&reader, POLICY) == Target::Unknown);
    let mut reader = Fake::new(101);
    let mut next = snapshot(101);
    next.state = WindowState::Maximized;
    reader.after = Some(next);
    assert!(source.initial_with(&reader, POLICY) == Target::Unknown);
    reader.focus.set(hwnd(0));
    assert!(source.initial_with(&reader, POLICY) == Target::Unknown);
    assert!(source.slots.active.is_empty());
}

#[test]
fn transient_denial_never_issues_a_second_key_and_close_is_final() {
    let mut source = ForegroundSource::default();
    let mut reader = Fake::new(101);
    let one = id(source.initial_with(&reader, POLICY));
    for reason in [
        Target::Unknown,
        Target::Elevated,
        Target::Excluded,
        Target::FullscreenBlocked,
    ] {
        reader.verdict = Err(reason);
        assert!(source.recheck_with(&reader, one, POLICY) == reason);
    }
    reader.current.set(Err(SnapshotError::DpiContext));
    assert!(source.initial_with(&reader, POLICY) == Target::Unknown);
    reader = Fake::new(101);
    assert_eq!(one, id(source.initial_with(&reader, POLICY)));
    reader.current.set(Err(SnapshotError::WindowGone));
    assert!(source.recheck_with(&reader, one, POLICY) == Target::Unknown);
    assert_ne!(one, id(source.initial_with(&Fake::new(101), POLICY)));
}

fn process(name: &str) -> ProcessNameQuery {
    ProcessNameQuery::Resolved {
        executable_name: name.into(),
    }
}

#[test]
fn shell_surfaces_self_and_uncertain_host_are_excluded_but_explorer_folder_is_eligible() {
    let pid = std::process::id().wrapping_add(1);
    let app = process("app.exe");
    let classify = |class: &str, name: &ProcessNameQuery| native::classify(pid, class, name, &[]);
    for class in ["Progman", "WorkerW"] {
        assert!(classify(class, &app) == Err(Target::Desktop));
    }
    for class in [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "TaskSwitcherWnd",
        "MultitaskingViewFrame",
        "NotificationCenter",
    ] {
        assert!(classify(class, &app) == Err(Target::Excluded));
    }
    for name in [
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "shellhost.exe",
    ] {
        assert!(classify("unknown", &process(name)) == Err(Target::Excluded));
    }
    assert!(classify("CabinetWClass", &process("explorer.exe")) == Ok(false));
    for host in ["applicationframehost.exe", "wwahost.exe", "WWAHost.EXE"] {
        assert!(classify("App", &process(host)) == Err(Target::Unknown));
        assert!(
            native::classify(pid, "App", &process(host), &[host.into()]) == Err(Target::Unknown)
        );
    }
    assert!(native::classify(std::process::id(), "Hint", &app, &[]) == Err(Target::Excluded));
    assert!(classify("", &app) == Err(Target::Unknown));
}

#[test]
fn protected_list_and_fail_closed_privacy() {
    let pid = std::process::id().wrapping_add(1);
    assert!(native::classify(pid, "App", &process("wechat.exe"), &[]) == Ok(true));
    assert!(
        native::classify(
            pid,
            "App",
            &process("app.exe"),
            &[r"C:\Private\App.exe".into()]
        ) == Ok(true)
    );
    assert!(
        native::classify(
            pid,
            "App",
            &ProcessNameQuery::AccessDenied { last_error: 5 },
            &[]
        ) == Err(Target::Unknown)
    );
}

#[test]
fn independent_visible_confirmed_not_cloaked_required() {
    let normal = WindowState::Normal;
    for (independent, visible, cloaked, state) in [
        (None, true, Some(false), normal),
        (Some(false), true, Some(false), normal),
        (Some(true), false, Some(false), normal),
        (Some(true), true, None, normal),
        (Some(true), true, Some(true), normal),
        (Some(true), true, Some(false), WindowState::Minimized),
    ] {
        assert!(native::permission(independent, visible, cloaked, state).is_err());
    }
    assert!(native::permission(Some(true), true, Some(false), normal).is_ok());
}

#[test]
fn full_monitor_uses_dwm_bounds_and_distinguishes_maximized_and_offset() {
    let screen = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let mut sample = snapshot(101);
    assert!(
        native::check_screen(&sample, false, || Some(screen)) == Err(Target::FullscreenBlocked)
    );
    assert!(native::check_screen(&sample, true, || panic!()).is_ok());
    assert!(native::check_screen(&sample, false, || None) == Err(Target::Unknown));
    sample.state = WindowState::Maximized;
    assert!(native::check_screen(&sample, false, || Some(screen)).is_ok());
    sample.state = WindowState::Normal;
    let WindowFrame::Current(mut frame) = sample.frame else {
        unreachable!()
    };
    frame.visible.x += 1;
    sample.frame = WindowFrame::Current(frame);
    assert!(native::check_screen(&sample, false, || Some(screen)).is_ok());
    frame.source = FrameSource::OuterFallback { dwm_hresult: -1 };
    sample.frame = WindowFrame::Current(frame);
    assert!(native::check_screen(&sample, false, || Some(screen)) == Err(Target::Unknown));
}

#[test]
fn backspace_waits_for_a_real_foreground_departure() {
    let mut source = ForegroundSource::default();
    let mut selection = Selection::default();
    let mut groups = Groups::new();
    let one = source.initial_with(&Fake::new(101), POLICY);
    let round = selection
        .start(0, one, Setup::Ready, &groups)
        .changed
        .unwrap()
        .round;
    let mut deliver = |selection: &mut Selection, groups: &mut Groups, reader: &Fake, now| {
        if let Some(target) = source.event_with(reader, POLICY) {
            selection.apply(round, now, Event::Foreground(target), groups);
        }
    };
    deliver(&mut selection, &mut groups, &Fake::new(102), 1);
    selection.apply(round, 2, Event::Backspace, &mut groups);
    let after_backspace = selection.snapshot();
    let mut uncertain = Fake::new(102);
    uncertain.verdict = Err(Target::Unknown);
    let mut unstable = Fake::new(103);
    unstable.switch = true;
    let unreadable = Fake::new(102);
    unreadable.current.set(Err(SnapshotError::DpiContext));
    let mut denied = Fake::new(102);
    denied.verdict = Err(Target::Excluded);
    for transient in [uncertain, unreadable, denied, unstable, Fake::new(0)] {
        deliver(&mut selection, &mut groups, &transient, 3);
        deliver(&mut selection, &mut groups, &Fake::new(102), 4);
        assert_eq!(selection.snapshot(), after_backspace);
        assert_eq!(selection.deadline_ms(), Some(30_002));
    }
    let other = Fake::new(103);
    other.current.set(Err(SnapshotError::DpiContext));
    deliver(&mut selection, &mut groups, &other, 5);
    assert_eq!(selection.snapshot(), after_backspace);
    deliver(&mut selection, &mut groups, &Fake::new(102), 6);
    assert_eq!(selection.members().len(), 2);
    selection.apply(round, 7, Event::Backspace, &mut groups);
    let mut shell = Fake::new(105);
    shell.verdict = Err(Target::Excluded);
    deliver(&mut selection, &mut groups, &shell, 8);
    deliver(&mut selection, &mut groups, &Fake::new(102), 9);
    assert_eq!(selection.members().len(), 2);
    let mut blocked = Fake::new(102);
    blocked.verdict = Err(Target::FullscreenBlocked);
    deliver(&mut selection, &mut groups, &blocked, 10);
    assert!(selection.snapshot().is_none());
}

#[test]
fn fullscreen_precedes_unverified_privacy_and_permissions_except_for_shell_surfaces() {
    let screen = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let pid = std::process::id().wrapping_add(1);
    let denied = ProcessNameQuery::AccessDenied { last_error: 5 };
    let probe = |class: &str, app: &ProcessNameQuery, independent| {
        native::candidate(
            pid,
            Some(class),
            app,
            &[],
            || native::permission(independent, true, Some(false), WindowState::Normal),
            || native::check_screen(&snapshot(101), false, || Some(screen)),
        )
    };
    assert!(probe("Progman", &denied, None) == Err(Target::Desktop));
    assert!(probe("TaskSwitcherWnd", &denied, None) == Err(Target::Excluded));
    assert!(probe("App", &process("shellexperiencehost.exe"), None) == Err(Target::Excluded));
    assert!(probe("App", &denied, Some(true)) == Err(Target::FullscreenBlocked));
    assert!(probe("App", &process("app.exe"), Some(false)) == Err(Target::FullscreenBlocked));
    assert!(probe("App", &process("wechat.exe"), None) == Err(Target::FullscreenBlocked));
}

#[test]
fn fullscreen_during_last_permission_check_is_still_a_cancellation() {
    let mut source = ForegroundSource::default();
    let mut reader = Fake::new(101);
    let first = source.initial_with(&reader, POLICY);
    assert!(matches!(first, Target::Ordinary(_)));
    reader.next_verdict.set(Some(Ok(false)));
    reader.verdict = Err(Target::FullscreenBlocked);
    assert!(source.event_with(&reader, POLICY) == Some(Target::FullscreenBlocked));
}

#[test]
fn unavailable_class_does_not_prove_shell_or_selection_eligibility() {
    check_uncertain_class(None);
}

#[test]
fn generic_class_does_not_prove_shell_or_selection_eligibility() {
    check_uncertain_class(Some("Windows.UI.Core.CoreWindow"));
}

fn probe(owner: u32, class: Option<&str>, name: &str, full: bool) -> Result<bool, Target> {
    native::candidate(
        owner,
        class,
        &process(name),
        &[],
        || Ok(()),
        || {
            if full {
                Err(Target::FullscreenBlocked)
            } else {
                Ok(())
            }
        },
    )
}

fn check_uncertain_class(class: Option<&str>) {
    let pid = std::process::id().wrapping_add(1);
    assert!(probe(pid, class, "app.exe", true) == Err(Target::FullscreenBlocked));
    assert!(probe(pid, class, "app.exe", false) == Err(Target::Unknown));
    assert!(probe(pid, class, "shellexperiencehost.exe", true) == Err(Target::Excluded));
    assert!(probe(std::process::id(), class, "app.exe", true) == Err(Target::Excluded));
}

#[test]
fn explorer_needs_positive_shell_or_folder_evidence() {
    let pid = std::process::id().wrapping_add(1);
    let explorer = |class, full| probe(pid, class, "explorer.exe", full);
    assert!(explorer(Some("Shell_TrayWnd"), true) == Err(Target::Excluded));
    for folder in ["CabinetWClass", "ExploreWClass"] {
        assert!(explorer(Some(folder), false) == Ok(false));
    }
    for class in [
        None,
        Some("Windows.UI.Core.CoreWindow"),
        Some("NewExplorerSurface"),
    ] {
        assert!(explorer(class, true) == Err(Target::FullscreenBlocked));
        assert!(explorer(class, false) == Err(Target::Unknown));
    }
}

#[test]
fn review_expected_hwnd_rejects_two_consistent_reads_of_another_window() {
    for started in [false, true] {
        let mut source = ForegroundSource::default();
        let b = hwnd(102);
        if started {
            source.initial_with(&Fake::new(102), POLICY);
        }
        // 外层两次均看到 B，源内部连续两次看到 C，异步通知尚未送达。
        assert!(source
            .sample_with(&Fake::new(103), POLICY, Some(b), None)
            .is_err());
        assert!(!source.slots.active.contains_key(&103));
        assert!(source
            .sample_with(&Fake::new(102), POLICY, Some(b), None)
            .unwrap()
            .is_some());
    }
}

#[test]
fn last_foreground_thread_cannot_select_an_untracked_replacement() {
    // 已选 A，H 的前台和 Enter 已排队，但 H 换代通知尚未到达。快照线程为 20。
    let mut source = ForegroundSource::default();
    source.initial_with(&Fake::new(101), POLICY);
    for thread in [19, 0] {
        assert!(source
            .sample_with(&Fake::new(102), POLICY, Some(hwnd(102)), Some(thread))
            .is_err());
        assert!(!source.tracks(hwnd(102)));
        assert_eq!(source.last_foreground, Some(101));
    }
    assert!(source
        .sample_with(&Fake::new(102), POLICY, Some(hwnd(102)), Some(20))
        .unwrap()
        .is_some());
}
