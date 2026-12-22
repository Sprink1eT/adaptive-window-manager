//! 合成与钩子同形的事件，不启动观察线程。
use std::sync::{mpsc, Arc};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_MOVESIZEEND as END, EVENT_SYSTEM_MOVESIZESTART as START,
};
use wm_core::frame_geometry::Rect;
use wm_core::manual_preference::{PreferenceTolerance, WeakPreference};

use super::tests::{first_new, Fake, H1, H2, R1};
use super::tests_manual_sample::{dragging, setup};
use super::{
    ManualPreferenceSession, ObservationCore, ObservationEvent, ObservationSink,
    PendingManualSample, WinEventKind,
};

const LIMIT: PreferenceTolerance = PreferenceTolerance {
    size: 12,
    position: 8,
};
type Core = ObservationCore<Fake>;

fn enable(core: &mut Core) -> ManualPreferenceSession {
    let window = core.tracked_cloned(H1).unwrap().observed();
    let session = core.start_preferences(window, LIMIT).unwrap();
    core.api.tick.set(core.api.tick.get() + 100);
    session
}

fn position(x: i32) -> Rect {
    Rect { x, ..R1 }
}

fn begin(core: &mut Core, stamp: u32) {
    dragging(core);
    let (events, sample) = core.dispatch_timed(START, H1, 0, 0, stamp);
    core.api.guis.borrow_mut().clear();
    assert!(events.is_empty() && sample.is_none());
}

fn end(core: &mut Core, rect: Rect) -> (Vec<ObservationEvent>, Option<PendingManualSample>) {
    core.api.defaults_for(H1, 10, 100, rect);
    core.dispatch_timed(END, H1, 0, 0, core.api.tick.get() as u32)
}

fn adjust(core: &mut Core, rect: Rect) -> PendingManualSample {
    begin(core, core.api.tick.get() as u32);
    let (events, sample) = end(core, rect);
    assert!(matches!(
        events.as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { .. }]
    ));
    sample.unwrap()
}

fn finish(core: &Core, sample: PendingManualSample) {
    let monitor = core.api.monitor.borrow();
    let m = monitor.as_ref().unwrap();
    sample.finish(Some((&m.monitor_key, m.work_area, m.dpi.unwrap())));
}

struct Sink(mpsc::Sender<(ObservationEvent, Option<PendingManualSample>)>);
impl ObservationSink for Sink {
    fn on_observation(&self, event: &ObservationEvent) {
        self.0.send((event.clone(), None)).unwrap();
    }
    fn on_manual_sample(&self, event: &ObservationEvent, sample: PendingManualSample) {
        self.0.send((event.clone(), Some(sample))).unwrap();
    }
}

#[test]
fn one_dispatch_preserves_event_and_attaches_only_selected_evidence() {
    let mut core = setup();
    let (tx, rx) = mpsc::channel();
    let sink: Arc<dyn ObservationSink> = Arc::new(Sink(tx));
    begin(&mut core, 100_000);
    let (events, sample) = end(&mut core, position(120));
    super::worker::emit(&sink, events, sample);
    assert!(matches!(
        rx.try_recv(),
        Ok((ObservationEvent::ManualMoveSizeEnded { .. }, None))
    ));
    assert_eq!(core.api.monitor_reads.get(), 0);
    let session = enable(&mut core);
    for (x, expected) in [
        (150, None),
        (162, Some(WeakPreference::Position { x: 108, y: 67 })),
    ] {
        begin(&mut core, 100_050);
        let (events, sample) = end(&mut core, position(x));
        super::worker::emit(&sink, events, sample);
        let (event, sample) = rx.try_recv().unwrap();
        assert!(matches!(
            event,
            ObservationEvent::ManualMoveSizeEnded {
                started_at_ms: 100_050,
                ..
            }
        ));
        finish(&core, sample.unwrap());
        assert_eq!(session.take(), expected);
        assert!(session.take().is_none() && rx.try_recv().is_err());
    }
    assert_eq!(core.api.monitor_reads.get(), 4);
}

#[test]
fn size_requires_two_comparable_resizes_and_ignores_duplicate_end() {
    let mut core = setup();
    let session = enable(&mut core);
    for (width, expected) in [
        (830, None),
        (900, None),
        (
            915,
            Some(WeakPreference::Size {
                width: 610,
                height: 400,
            }),
        ),
    ] {
        let sample = adjust(&mut core, Rect { width, ..R1 });
        finish(&core, sample);
        assert_eq!(session.take(), expected);
    }
    assert!(end(&mut core, R1).1.is_none());
    assert!(session.take().is_none());
}

#[test]
fn unverified_starts_and_pre_session_notifications_never_learn_or_block_ordinary_saves() {
    for stamp in [0, 100_101, 100_100 + (1 << 31), 99_999, 100_000, 100_001] {
        let mut core = setup();
        let session = enable(&mut core);
        if stamp == 100_001 {
            core.api.drag_target.set(H2);
        }
        begin(&mut core, stamp);
        let (events, sample) = end(&mut core, position(150));
        assert!(sample.is_none());
        assert_eq!(
            matches!(
                events.as_slice(),
                [ObservationEvent::ManualMoveSizeEnded { .. }]
            ),
            (99_999..=100_001).contains(&stamp)
        );
        core.api.drag_target.set(H1);
        let second = adjust(&mut core, position(162));
        finish(&core, second);
        assert!(session.take().is_none());
    }
}

#[test]
fn wrap_and_delayed_marks_use_event_clock() {
    for kind in 0..=3 {
        let wrap = 1u64 << 32;
        let mut core = setup();
        core.api.tick.set(wrap - 2_000);
        let session = enable(&mut core);
        let tracked = core.tracked_cloned(H1).unwrap();
        let window = tracked.observed();
        core.api.tick.set(wrap - 1_205);
        match kind {
            1 => assert!(core.mark_programmatic_write(&window)),
            2 => assert!(core.mark_programmatic_write_by_identity(&tracked.identity.unwrap())),
            3 => {
                let (mark, cancelled) = super::PendingFitWriteMark::new();
                assert!(core.mark_if_idle(&window, cancelled));
                mark.keep();
            }
            _ => {}
        }
        core.api.tick.set(wrap + 30);
        begin(&mut core, u32::MAX - 4);
        let (events, sample) = end(&mut core, position(150));
        if kind == 0 {
            assert!(
                matches!(events.as_slice(),[ObservationEvent::ManualMoveSizeEnded {started_at_ms,..}] if *started_at_ms==wrap-5)
            );
            finish(&core, sample.unwrap());
        } else {
            assert!(sample.is_none());
        }
        let second = adjust(&mut core, position(162));
        finish(&core, second);
        assert_eq!(session.take().is_some(), kind == 0);
    }
}

#[test]
fn runtime_rejection_monitor_change_and_reordered_queue_do_not_publish() {
    for rejection in 0..=3 {
        let mut core = setup();
        let session = enable(&mut core);
        let first = adjust(&mut core, position(150));
        let second = adjust(&mut core, position(162));
        finish(&core, first);
        match rejection {
            0 => second.finish(None),
            1 => {
                core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(120);
                finish(&core, second);
            }
            2 => {
                begin(&mut core, 100_100);
                finish(&core, second);
            }
            _ => {
                core.dispatch_timed(EVENT_OBJECT_HIDE, H1, 0, 0, 100_100);
                finish(&core, second);
            }
        }
        assert!(session.take().is_none());
    }
}

#[test]
fn unconsumed_reference_invalidated_by_changed_workspace_or_retirement() {
    for kind in 0..=4 {
        let mut core = setup();
        let session = enable(&mut core);
        for x in [150, 162] {
            let sample = adjust(&mut core, position(x));
            finish(&core, sample);
        }
        match kind {
            0 => {
                core.api.defaults_for(H1, 10, 100, position(200));
                core.dispatch_timed(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 100_100);
            }
            1 => {
                core.dispatch_timed(EVENT_OBJECT_DESTROY, H1, 0, 0, 100_100);
            }
            2 => {
                let window = core.tracked_cloned(H1).unwrap().observed();
                core.forget(&window);
            }
            3 => {
                drop(enable(&mut core));
            }
            _ => {
                core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(120);
                let sample = adjust(&mut core, position(155));
                finish(&core, sample);
            }
        }
        assert!(session.take().is_none());
    }
}

#[test]
fn disabled_and_replaced_sessions_cannot_receive_pending_candidates() {
    let mut core = setup();
    let session = enable(&mut core);
    let first = adjust(&mut core, position(150));
    finish(&core, first);
    let old = adjust(&mut core, position(162));
    drop(session);
    let reads = core.api.monitor_reads.get();
    begin(&mut core, 100_100);
    assert!(end(&mut core, position(165)).1.is_none());
    assert_eq!(core.api.monitor_reads.get(), reads);
    let next = enable(&mut core);
    finish(&core, old);
    let sample = adjust(&mut core, position(160));
    finish(&core, sample);
    assert!(next.take().is_none());
}

#[test]
fn reused_serial_and_another_instance_of_same_app_are_not_selected() {
    let mut core = setup();
    let old = core.tracked_cloned(H1).unwrap().observed();
    let mut other = setup();
    assert_eq!(
        old.instance_key(),
        other.tracked_cloned(H1).unwrap().observed().instance_key()
    );
    assert!(other.start_preferences(old, LIMIT).is_none());
    let _session = enable(&mut core);
    let app = core.tracked_cloned(H1).unwrap().app_key;
    core.api.defaults_for(H2, 10, 100, R1);
    core.api.queue_app_key(H2, app.clone());
    let second = first_new(&core.handle_win_event(WinEventKind::Created, H2));
    assert_eq!(old.app_id, second.app_id);
    core.api.drag_target.set(H2);
    core.dispatch_timed(START, H2, 0, 0, 100_050);
    core.api.defaults_for(H2, 10, 100, position(150));
    core.api.queue_app_key(H2, app);
    let (events, sample) = core.dispatch_timed(END, H2, 0, 0, 100_100);
    assert!(matches!(
        events.as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { .. }]
    ));
    assert!(sample.is_none() && core.api.monitor_reads.get() == 0);
}

#[test]
fn slow_receiver_keeps_only_the_latest_pair_and_requires_both_approvals() {
    for reject in [true, false] {
        let mut core = setup();
        let session = enable(&mut core);
        let old = adjust(&mut core, position(150));
        let earlier = adjust(&mut core, position(155));
        let latest = adjust(&mut core, position(160));
        finish(&core, old);
        if reject {
            earlier.finish(None);
        } else {
            finish(&core, earlier);
        }
        assert_eq!(session.take(), None);
        finish(&core, latest);
        assert_eq!(session.take().is_some(), !reject);
    }
}

#[test]
fn stopping_mid_drag_clears_evidence_and_preserves_end_for_the_original_recorder() {
    let mut core = setup();
    let session = enable(&mut core);
    begin(&mut core, 100_050);
    core.api.defaults_for(H1, 10, 100, position(130));
    dragging(&core);
    core.dispatch_timed(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 100_060);
    assert!(core
        .tracked_cloned(H1)
        .unwrap()
        .manual
        .unwrap()
        .pending
        .is_none());
    drop(session);
    let (events, sample) = end(&mut core, position(150));
    assert!(sample.is_none());
    assert!(matches!(
        events.as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { .. }]
    ));
    assert!(core.tracked_cloned(H1).unwrap().manual.is_none());
}

#[test]
fn upgraded_receiver_cannot_outlive_the_selected_window_or_a_replaced_session() {
    for queued in [false, true] {
        for retire in 0..4 {
            let mut core = setup();
            let session = enable(&mut core);
            let first = adjust(&mut core, position(150));
            finish(&core, first);
            let mut latest = Some(adjust(&mut core, position(162)));
            if !queued {
                finish(&core, latest.take().unwrap());
            }
            // 模拟 finish 升级了弱引用、尚未取得互斥锁的间隙。
            let pin = core
                .active
                .get(&super::core::raw_hwnd(H1))
                .unwrap()
                .manual
                .as_ref()
                .unwrap()
                .session
                .clone()
                .unwrap();
            let snapshot = core.tracked_cloned(H1).unwrap();
            match retire {
                0 => core.forget(&snapshot.observed()),
                1 => {
                    core.dispatch_timed(EVENT_OBJECT_DESTROY, H1, 0, 0, 100_100);
                }
                2 => drop(enable(&mut core)),
                _ => {
                    let _guard = pin.lock().unwrap();
                    core.dispatch_timed(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 100_100);
                }
            }
            if let Some(latest) = latest {
                finish(&core, latest);
            }
            assert_eq!(session.take(), None, "queued={queued}, retire={retire}");
            drop(snapshot);
            drop(pin);
        }
    }
}

#[test]
fn same_rect_location_requires_verified_unchanged_context_for_ready_and_pending_results() {
    for queued in [false, true] {
        for drift in 0..7 {
            let mut core = setup();
            let session = enable(&mut core);
            let earlier = adjust(&mut core, position(150));
            finish(&core, earlier);
            let mut latest = Some(adjust(&mut core, position(162)));
            if !queued {
                finish(&core, latest.take().unwrap());
            }
            let original = core.api.monitor.borrow().clone();
            match drift {
                0 => {}
                1 => {
                    core.api
                        .monitor
                        .borrow_mut()
                        .as_mut()
                        .unwrap()
                        .work_area
                        .height -= 40
                }
                2 => core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(96),
                3 => core
                    .api
                    .queue(H1, Err(crate::window_snapshot::SnapshotError::WindowGone)),
                4 => {
                    core.api.monitor.replace(None);
                }
                5 => {
                    core.api.monitor.borrow_mut().as_mut().unwrap().monitor_key =
                        crate::monitor::monitor_key_for_device("other")
                }
                _ => core.api.queue_privacy(
                    H1,
                    crate::process_privacy::PrivacyCheckVerdict::SkippedPrivacyApp,
                ),
            }
            let (events, sample) =
                core.dispatch_timed(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 100_100);
            assert!(events.is_empty() && sample.is_none());
            if drift == 6 {
                assert_eq!(core.api.monitor_reads.get(), 4);
            }
            core.api.monitor.replace(original);
            if let Some(latest) = latest {
                finish(&core, latest);
            }
            assert_eq!(
                session.take().is_some(),
                drift == 0,
                "queued={queued}, drift={drift}"
            );
        }
    }
}

#[test]
fn acceptance_untracked_slots_lose_their_origin_on_all_four_skip_paths() {
    use super::ObservationSkipReason::{ExistingAtStartup, InvalidWindow};
    use windows::Win32::UI::WindowsAndMessaging::{EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW};

    // 未建立观察引用前，夹具登记的槽与同进程其他槽对接收方完全相同。
    for (baseline, reason) in [(true, ExistingAtStartup), (false, InvalidWindow)] {
        for event in [EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW] {
            let mut core = Core::new(super::ObservationConfig::for_process(10), Fake::new());
            for hwnd in [H1, H2] {
                core.api.set_pid(hwnd, 10);
                if baseline {
                    core.api.top.borrow_mut().push(hwnd);
                }
            }
            core.seed_baseline();
            let (target, a) = core.dispatch_timed(event, H1, 0, 0, 99_990);
            let (other, b) = core.dispatch_timed(event, H2, 0, 0, 99_990);
            assert!(a.is_none() && b.is_none());
            assert_eq!(
                target,
                [ObservationEvent::Skipped {
                    window: None,
                    reason
                }]
            );
            assert_eq!(target, other);
        }
    }
}

#[test]
fn acceptance_bound_target_keeps_its_identity_until_retirement() {
    use super::ObservationSkipReason::InvalidWindow;
    use crate::window_snapshot::SnapshotError;
    use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE as CREATE;

    let mut core = setup();
    let _session = enable(&mut core);
    let target = core.tracked_cloned(H1).unwrap().observed();
    core.api.queue(H1, Err(SnapshotError::WindowGone));
    for (hwnd, window) in [(H1, Some(target)), (H2, None)] {
        let (events, sample) = core.dispatch_timed(CREATE, hwnd, 0, 0, 100_050);
        assert!(sample.is_none());
        assert_eq!(
            events,
            [ObservationEvent::Skipped {
                window,
                reason: InvalidWindow
            }]
        );
    }
    let (retired, _) = core.dispatch_timed(EVENT_OBJECT_DESTROY, H1, 0, 0, 100_060);
    assert_eq!(
        retired,
        [ObservationEvent::WindowDestroyed { window: target }]
    );
    let next = first_new(&core.dispatch_timed(CREATE, H1, 0, 0, 100_070).0);
    assert_ne!(target, next);
    assert_eq!(target.app_id, next.app_id);
    assert_eq!(target.generation + 1, next.generation);
    assert!(core.start_preferences(target, LIMIT).is_none());
}

#[test]
fn acceptance_other_manual_end_can_match_an_ordinary_skip_exactly() {
    use super::ObservationSkipReason::PermissionDenied;
    use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE;

    let mut core = setup();
    let _session = enable(&mut core);
    let target = core.tracked_cloned(H1).unwrap();
    core.api.defaults_for(H2, 10, 100, R1);
    core.api.queue_app_key(H2, target.app_key.clone());
    core.api.set_visible(H2, false);
    let (ordinary, a) = core.dispatch_timed(EVENT_OBJECT_CREATE, H2, 0, 0, 100_020);
    let other = core.tracked_cloned(H2).unwrap().observed();
    assert_ne!(target.observed(), other);
    assert_eq!(target.observed().app_id, other.app_id);
    assert_eq!(
        ordinary,
        [ObservationEvent::Skipped {
            window: Some(other),
            reason: PermissionDenied
        }]
    );

    // 未收到中间位置通知，结束门禁失败。接收方没有 START，也看不到跳过来自 END。
    core.api.set_visible(H2, true);
    let (start, b) = core.dispatch_timed(START, H2, 0, 0, 100_050);
    core.api.defaults_for(H2, 10, 100, position(150));
    core.api.set_visible(H2, false);
    let (manual, c) = core.dispatch_timed(END, H2, 0, 0, 100_090);
    assert!(a.is_none() && b.is_none() && c.is_none());
    assert!(start.is_empty());
    assert_eq!(ordinary, manual);
}
