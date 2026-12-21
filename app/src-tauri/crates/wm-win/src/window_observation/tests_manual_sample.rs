//! 只用 Fake，走原观察状态机。
use super::tests::{core_with, first_new, rect_of, Fake, H1, R1};
use super::{GuiSignals, ManualSample, ObservationCore, ObservationEvent, WinEventKind::*};
use crate::monitor::{monitor_key_for_device, MonitorInfo};
use wm_core::frame_geometry::Rect;
use wm_core::manual_preference::{PreferenceTolerance, WeakPreference};

const LIMIT: PreferenceTolerance = PreferenceTolerance {
    size: 12,
    position: 8,
};

pub(super) fn setup() -> ObservationCore<Fake> {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.drag_target.set(H1);
    fake.monitor.replace(Some(MonitorInfo {
        monitor_key: monitor_key_for_device("screen"),
        work_area: rect_of(0, 0, 1920, 1040),
        dpi: Some(144),
    }));
    let mut core = core_with(fake);
    first_new(&core.handle_win_event(Created, H1));
    core
}

pub(super) fn dragging(core: &ObservationCore<Fake>) {
    core.api.queue_gui(
        H1,
        Some(GuiSignals {
            in_move_size: true,
            focused: true,
            caret_visible: false,
        }),
    );
}

fn begin(core: &mut ObservationCore<Fake>) {
    dragging(core);
    let (events, sample) = core.handle_win_event_with_sample(MoveSizeStart, H1);
    // 若起点被前置门禁拦截，不能让剩余的拖动读数污染结束门禁。
    core.api.guis.borrow_mut().clear();
    assert!(events.is_empty() && sample.is_none());
}

fn end(core: &mut ObservationCore<Fake>, rect: Rect) -> Option<ManualSample> {
    core.api.defaults_for(H1, 10, 100, rect);
    core.handle_win_event_with_sample(MoveSizeEnd, H1).1
}

fn move_to(core: &mut ObservationCore<Fake>, x: i32) -> ManualSample {
    begin(core);
    end(core, Rect { x, ..R1 }).unwrap()
}

#[test]
fn fractional_edge_resize_preserves_size_on_both_axes() {
    let mut core = setup();
    core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(192);
    core.api
        .defaults_for(H1, 10, 100, rect_of(21, 21, 1899, 1019));
    begin(&mut core);
    let first = end(&mut core, rect_of(11, 11, 1909, 1029)).unwrap();
    begin(&mut core);
    let second = end(&mut core, rect_of(1, 1, 1919, 1039)).unwrap();
    assert_eq!(
        first.infer_with(&second, LIMIT),
        Some(WeakPreference::Size {
            width: 960,
            height: 520
        })
    );
}

#[test]
fn fractional_edge_move_on_negative_monitor_does_not_change_size() {
    let mut core = setup();
    let area = rect_of(-1920, -1040, 1920, 1040);
    core.api.work_area_override.set(Some(Some(area)));
    {
        let mut monitor = core.api.monitor.borrow_mut();
        let current = monitor.as_mut().unwrap();
        current.dpi = Some(192);
        current.work_area = area;
    }
    let at = |offset| rect_of(area.x + offset, area.y + offset, 1909, 1029);
    core.api.defaults_for(H1, 10, 100, at(0));
    begin(&mut core);
    let first = end(&mut core, at(4)).unwrap();
    begin(&mut core);
    let second = end(&mut core, at(11)).unwrap();
    assert_eq!(
        first.infer_with(&second, LIMIT),
        Some(WeakPreference::Position { x: 5, y: 5 })
    );
}

#[test]
fn fractional_conversion_rejects_physical_overflow_and_collapsed_sizes() {
    for (dpi, rect) in [
        (192, rect_of(2, 1, 1919, 1039)),
        (192, rect_of(1, 2, 1919, 1039)),
        (960, rect_of(1, 1, 1, 100)),
        (960, rect_of(1, 1, 100, 1)),
    ] {
        let mut core = setup();
        core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(dpi);
        core.api
            .defaults_for(H1, 10, 100, rect_of(rect.x, rect.y, 200, 200));
        begin(&mut core);
        assert!(end(&mut core, rect).is_none());
    }
}

#[test]
fn same_tick_distinct_moves_but_no_duplicate_reverse_or_cross_session() {
    let mut core = setup();
    let first = move_to(&mut core, 150);
    let second = move_to(&mut core, 162);
    assert_eq!(
        first.infer_with(&second, LIMIT),
        Some(WeakPreference::Position { x: 108, y: 67 })
    );
    assert_eq!(first.infer_with(&first, LIMIT), None);
    assert_eq!(second.infer_with(&first, LIMIT), None);
    let mut other = setup();
    let _ = move_to(&mut other, 150);
    assert_eq!(first.infer_with(&move_to(&mut other, 162), LIMIT), None);
}

#[test]
fn simultaneous_windows_of_one_app_cannot_supply_each_others_samples() {
    use super::tests::H2;
    let mut core = setup();
    let first = move_to(&mut core, 150);
    let app = core.tracked_cloned(H1).unwrap().app_key;
    core.api.defaults_for(H2, 10, 100, R1);
    core.api.queue_app_key(H2, app.clone());
    first_new(&core.handle_win_event(Created, H2));
    core.api.drag_target.set(H2);
    for x in [145, 150] {
        core.api.queue_app_key(H2, app.clone());
        core.api.queue_gui(
            H2,
            Some(GuiSignals {
                in_move_size: true,
                focused: true,
                caret_visible: false,
            }),
        );
        core.handle_win_event_with_sample(MoveSizeStart, H2);
        core.api.defaults_for(H2, 10, 100, Rect { x, ..R1 });
        core.api.queue_app_key(H2, app.clone());
        let second = core
            .handle_win_event_with_sample(MoveSizeEnd, H2)
            .1
            .unwrap();
        assert_eq!(first.infer_with(&second, LIMIT), None);
    }
}

#[test]
fn default_path_does_not_probe_or_allocate() {
    let mut core = setup();
    core.handle_win_event(MoveSizeStart, H1);
    core.api.defaults_for(H1, 10, 100, Rect { x: 150, ..R1 });
    assert!(matches!(
        core.handle_win_event(MoveSizeEnd, H1).as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { .. }]
    ));
    assert_eq!(core.api.monitor_reads.get(), 0);
    assert!(core.tracked_cloned(H1).unwrap().manual.is_none());
}

#[test]
fn another_window_in_same_gui_thread_cannot_supply_drag_evidence() {
    for at_start in [true, false] {
        let mut core = setup();
        if at_start {
            core.api.drag_target.set(super::tests::H2);
        }
        begin(&mut core);
        if !at_start {
            core.api.drag_target.set(super::tests::H2);
            progress(&mut core, R1);
        }
        assert!(end(&mut core, MOVED).is_none());
    }
}

const MOVED: Rect = Rect { x: 150, ..R1 };

fn progress(core: &mut ObservationCore<Fake>, rect: Rect) {
    core.api.defaults_for(H1, 10, 100, rect);
    dragging(core);
    assert!(core
        .handle_win_event_with_sample(LocationChanged, H1)
        .1
        .is_none());
    core.api.guis.borrow_mut().clear();
}

#[test]
fn mixed_operation_even_if_the_final_frame_looks_like_a_move_or_resize() {
    let wider = Rect { width: 830, ..R1 };
    let mut core = setup();
    begin(&mut core);
    assert!(end(&mut core, Rect { x: 120, ..wider }).is_none());
    for (during, last) in [
        (wider, MOVED),
        (MOVED, wider),
        (rect_of(90, 100, 810, 600), wider),
    ] {
        let mut core = setup();
        begin(&mut core);
        progress(&mut core, during);
        assert!(end(&mut core, last).is_none());
    }
}

#[test]
fn left_and_top_resize_only_learn_size_and_mixed_kinds_do_not_pair() {
    let mut core = setup();
    begin(&mut core);
    progress(&mut core, rect_of(94, 100, 806, 600));
    let first = end(&mut core, rect_of(90, 85, 810, 615)).unwrap();
    begin(&mut core);
    let second = end(&mut core, rect_of(90, 85, 828, 600)).unwrap();
    assert_eq!(
        first.infer_with(&second, LIMIT),
        Some(WeakPreference::Size {
            width: 552,
            height: 400
        })
    );
    begin(&mut core);
    let third = end(&mut core, rect_of(91, 85, 828, 600)).unwrap();
    assert_eq!(second.infer_with(&third, LIMIT), None);
}

#[test]
fn distinct_cycles_require_verified_drag_and_balanced_boundaries() {
    let mut core = setup();
    assert!(end(&mut core, R1).is_none());
    core.handle_win_event_with_sample(MoveSizeStart, H1);
    assert!(end(&mut core, MOVED).is_none());
    begin(&mut core);
    begin(&mut core);
    assert!(end(&mut core, R1).is_none());
    begin(&mut core);
    assert!(end(&mut core, R1).is_none());
    let first = move_to(&mut core, 150);
    assert!(end(&mut core, R1).is_none());
    assert_eq!(first.infer_with(&move_to(&mut core, 165), LIMIT), None);
}

#[test]
fn hidden_recreated_or_pid_filtered_events_break_the_pending_cycle() {
    for boundary in [Created, Shown, Hidden, Destroyed] {
        let mut core = setup();
        begin(&mut core);
        core.handle_win_event(boundary, H1);
        assert!(end(&mut core, MOVED).is_none());
    }
    let mut core = setup();
    core.config.watched_process_id = 10;
    begin(&mut core);
    core.api.set_pid(H1, 11);
    core.handle_win_event_with_sample(MoveSizeEnd, H1);
    assert!(end(&mut core, MOVED).is_none());
}

#[test]
fn reused_slot_cannot_complete_old_start_or_pair_with_previous_generation() {
    let mut core = setup();
    let first = move_to(&mut core, 150);
    begin(&mut core);
    core.handle_win_event(Destroyed, H1);
    first_new(&core.handle_win_event(Created, H1));
    assert!(end(&mut core, R1).is_none());
    let _ = move_to(&mut core, 149);
    assert_eq!(first.infer_with(&move_to(&mut core, 150), LIMIT), None);
}

#[test]
fn default_entry_does_not_continue_optional_probe() {
    let mut core = setup();
    begin(&mut core);
    dragging(&core);
    core.handle_win_event(LocationChanged, H1);
    // 默认入口不消费这条拖动信号，不能让它误挡结束门禁。
    core.api.guis.borrow_mut().clear();
    assert_eq!(core.api.monitor_reads.get(), 1);
    core.api.defaults_for(H1, 10, 100, MOVED);
    let (events, sample) = core.handle_win_event_with_sample(MoveSizeEnd, H1);
    assert!(matches!(
        events.as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { .. }]
    ));
    assert!(sample.is_none());
    assert_eq!(core.api.monitor_reads.get(), 1);
}

#[test]
fn programmatic_undo_and_fit_overlap_remains_tainted_after_protection_expires() {
    use std::sync::{atomic::AtomicBool, Arc};
    for mark in 0..3 {
        let mut core = setup();
        let t = core.tracked_cloned(H1).unwrap();
        if mark == 0 {
            assert!(core.mark_if_idle(&t.observed(), Arc::new(AtomicBool::new(false))));
        }
        begin(&mut core);
        match mark {
            1 => assert!(core.mark_programmatic_write(&t.observed())),
            2 => assert!(core.mark_programmatic_write_by_identity(&t.identity.unwrap())),
            _ => {}
        }
        core.api.tick.set(200_000);
        assert!(end(&mut core, MOVED).is_none());
        let _ = move_to(&mut core, 160);
    }
}

#[test]
fn unverified_or_changed_context_cannot_supply_a_sample() {
    for (key, dpi) in [
        (monitor_key_for_device(""), Some(96)),
        ("mon_0000000000000000".to_owned(), Some(96)),
        ("invalid".to_owned(), Some(96)),
        (monitor_key_for_device("screen"), None),
        (monitor_key_for_device("screen"), Some(961)),
    ] {
        let mut core = setup();
        core.api.monitor.borrow_mut().as_mut().unwrap().monitor_key = key;
        core.api.monitor.borrow_mut().as_mut().unwrap().dpi = dpi;
        begin(&mut core);
        assert!(end(&mut core, MOVED).is_none());
    }
    let mut core = setup();
    begin(&mut core);
    core.api
        .work_area_override
        .set(Some(Some(rect_of(1, 0, 1920, 1040))));
    assert!(end(&mut core, MOVED).is_none());
    let mut core = setup();
    begin(&mut core);
    assert!(end(&mut core, Rect { x: -1, ..R1 }).is_none());
}

#[test]
fn monitor_dpi_and_physical_area_must_stay_equal_within_and_between_cycles() {
    for change in 0..3 {
        let mut core = setup();
        let first = move_to(&mut core, 150);
        begin(&mut core);
        let mut monitor = core.api.monitor.borrow().clone().unwrap();
        match change {
            0 => monitor.monitor_key = monitor_key_for_device("other"),
            1 => monitor.dpi = Some(145),
            _ => monitor.work_area.x = 1,
        }
        core.api
            .work_area_override
            .set(Some(Some(monitor.work_area)));
        core.api.monitor.replace(Some(monitor));
        assert!(end(&mut core, R1).is_none());
        assert_eq!(first.infer_with(&move_to(&mut core, 150), LIMIT), None);
    }
    let mut core = setup();
    begin(&mut core);
    core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(120);
    progress(&mut core, R1);
    core.api.monitor.borrow_mut().as_mut().unwrap().dpi = Some(144);
    assert!(end(&mut core, MOVED).is_none());
}

#[test]
fn multi_monitor_negative_origin_is_relative_and_dpi_scaled() {
    let mut core = setup();
    let area = rect_of(-1920, -40, 1920, 1040);
    core.api.work_area_override.set(Some(Some(area)));
    core.api.monitor.borrow_mut().as_mut().unwrap().work_area = area;
    core.api.defaults_for(H1, 10, 100, Rect { x: -1900, ..R1 });
    let first = move_to(&mut core, -1800);
    let second = move_to(&mut core, -1788);
    assert_eq!(
        first.infer_with(&second, LIMIT),
        Some(WeakPreference::Position { x: 88, y: 93 })
    );
}

#[test]
fn private_start_progress_or_end_does_not_reach_monitor() {
    use crate::process_privacy::PrivacyCheckVerdict::SkippedPrivacyApp;
    for phase in 0..3 {
        let mut core = setup();
        if phase == 0 {
            core.api.queue_privacy(H1, SkippedPrivacyApp);
        }
        begin(&mut core);
        if phase > 0 {
            core.api.queue_privacy(H1, SkippedPrivacyApp);
        }
        if phase == 1 {
            progress(&mut core, R1);
        }
        assert!(end(&mut core, MOVED).is_none());
        assert_eq!(core.api.monitor_reads.get(), u32::from(phase != 0));
    }
}

#[test]
fn unknown_role_elevation_app_identity_or_interaction_prevents_sampling() {
    use super::AppKey;
    use crate::window_snapshot::SnapshotError;
    for failure in 0..7 {
        for at_start in [true, false] {
            let mut core = setup();
            if !at_start {
                begin(&mut core);
            }
            match failure {
                0 => core.api.queue_app_key(H1, None),
                1 => core.api.queue_elevation(H1, Err(SnapshotError::WindowGone)),
                2 => core
                    .api
                    .queue(H1, Ok(super::tests::snap(H1, 10, 101, 1, MOVED))),
                3 => core.api.queue_gui(H1, None),
                4 => core.api.cloaked.set(None),
                5 => {
                    core.api.roles.borrow_mut().insert(1, (None, None));
                }
                _ => core.api.queue_app_key(
                    H1,
                    Some(AppKey {
                        text: format!("app_{:032x}", 2),
                        legacy: None,
                    }),
                ),
            }
            if at_start {
                begin(&mut core);
            }
            assert!(end(&mut core, MOVED).is_none());
        }
    }
}

#[test]
fn fallback_frame_or_non_normal_window_at_either_end_is_rejected() {
    use crate::window_snapshot::{FrameSource, WindowFrame, WindowState};
    for at_start in [true, false] {
        for fallback in [true, false] {
            let mut core = setup();
            if !at_start {
                begin(&mut core);
            }
            let mut snapshot =
                super::tests::snap(H1, 10, 100, 1, if at_start { R1 } else { MOVED });
            if fallback {
                let WindowFrame::Current(ref mut bounds) = snapshot.frame else {
                    unreachable!()
                };
                bounds.source = FrameSource::OuterFallback { dwm_hresult: -1 };
            } else {
                snapshot.state = WindowState::Maximized;
            }
            core.api.queue(H1, Ok(snapshot));
            if at_start {
                begin(&mut core);
            }
            assert!(end(&mut core, MOVED).is_none());
        }
    }
}
