//! 手动周期、等待期交互与过滤类测试（Fake 后端，见 `tests` 模块的替身与助手）。
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, SW_SHOWMINIMIZED, SW_SHOWNORMAL,
};
use wm_core::auto_fit_policy::{GeometrySource, WaitInteractionState};

use super::core::ObservationCore;
use super::tests::{core_with, first_new, rect_of, skip_reason, snap, Fake, H1, H2, R1, R2, R3};
use super::types::{ObservationEvent, ObservationSkipReason, WinEventKind};
use super::{ObservationConfig, ObservedWindow, PendingFitWriteMark};

#[test]
fn manual_cycle_completed_emits_manual_geometry() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let _window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R1)));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R2)));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R2)));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    let during = core.handle_win_event(WinEventKind::LocationChanged, H1);
    match &during[0] {
        ObservationEvent::GeometryChanged {
            source, rect: r, ..
        } => {
            assert_eq!(*source, GeometrySource::ManualInProgress);
            assert_eq!(*r, Some(R2));
        }
        other => panic!("预期拖动中几何变化，实际: {other:?}"),
    }
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    match &ended[0] {
        ObservationEvent::ManualMoveSizeEnded {
            source,
            rect: r,
            display_state,
            gate,
            ..
        } => {
            assert_eq!(*source, GeometrySource::ManualCompleted);
            assert_eq!(*r, Some(R2));
            assert_eq!(
                *display_state,
                wm_core::auto_fit_policy::DisplayState::Normal
            );
            assert_eq!(
                gate.interaction,
                wm_core::auto_fit_policy::InteractionState::Idle
            );
        }
        other => panic!("预期手动完成，实际: {other:?}"),
    }
}

#[test]
fn manual_end_without_start_and_without_change_produce_nothing() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let _window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let orphan = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    assert_eq!(skip_reason(&orphan), ObservationSkipReason::UnknownOrigin);
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R1)));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R1)));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeEnd, H1)
        .is_empty());
}

fn reserve_fit_mark(
    core: &mut ObservationCore<Fake>,
    window: &ObservedWindow,
) -> PendingFitWriteMark {
    let (pending, cancelled) = PendingFitWriteMark::new();
    core.mark_if_idle(window, cancelled).unwrap();
    pending
}

#[test]
fn cancelled_fit_mark_allows_next_manual_cycle() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let pending = reserve_fit_mark(&mut core, &window);
    pending.cancel();
    pending.cancel();
    drop(pending);
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R2);
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    assert!(
        matches!(
            ended.as_slice(),
            [ObservationEvent::ManualMoveSizeEnded {
                source: GeometrySource::ManualCompleted,
                rect: Some(R2),
                ..
            }]
        ),
        "{ended:?}"
    );
    assert_eq!(
        skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
        ObservationSkipReason::UnknownOrigin
    );
}

#[test]
fn cancellation_during_manual_cycle_keeps_only_prior_write_overlap() {
    for has_prior_write in [false, true] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
        if has_prior_write {
            assert!(reserve_fit_mark(&mut core, &window).claim_position());
        }
        let cancelled = reserve_fit_mark(&mut core, &window);
        assert!(core
            .handle_win_event(WinEventKind::MoveSizeStart, H1)
            .is_empty());

        // 两笔保护在开始时均未过期。只撤销尚未执行的这一笔，再结束同一手调。
        drop(cancelled);
        core.api.defaults_for(H1, 10, 100, R2);
        let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
        if has_prior_write {
            assert!(
                matches!(
                    ended.as_slice(),
                    [ObservationEvent::GeometryChanged {
                        source: GeometrySource::Unknown,
                        ..
                    }]
                ),
                "{ended:?}"
            );
        } else {
            assert!(
                matches!(
                    ended.as_slice(),
                    [ObservationEvent::ManualMoveSizeEnded {
                        source: GeometrySource::ManualCompleted,
                        rect: Some(R2),
                        ..
                    }]
                ),
                "{ended:?}"
            );
        }
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
            ObservationSkipReason::UnknownOrigin
        );
    }
}

#[test]
fn cancelled_fit_mark_preserves_other_write_protection() {
    for fit_also_protected in [false, true] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.defaults_for(H2, 10, 100, R1);
        let mut core = core_with(fake);
        let first = first_new(&core.handle_win_event(WinEventKind::Created, H1));
        let second = first_new(&core.handle_win_event(WinEventKind::Created, H2));
        let cancelled = reserve_fit_mark(&mut core, &first);
        if fit_also_protected {
            assert!(reserve_fit_mark(&mut core, &first).claim_position());
        } else {
            assert!(core.mark_programmatic_write(&first));
        }
        assert!(reserve_fit_mark(&mut core, &second).claim_position());
        cancelled.cancel();
        for hwnd in [H1, H2] {
            assert_programmatic_echo(&mut core, hwnd);
        }
    }
}

#[test]
fn cancelled_fit_mark_preserves_later_in_flight_mark() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let cancelled = reserve_fit_mark(&mut core, &window);
    let in_flight = reserve_fit_mark(&mut core, &window);
    drop(cancelled);
    assert!(in_flight.claim_position());
    assert_programmatic_echo(&mut core, H1);
}

#[test]
fn cancelling_old_fit_mark_preserves_reused_handle_protection() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let old = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let cancelled = reserve_fit_mark(&mut core, &old);
    core.handle_win_event(WinEventKind::Destroyed, H1);
    let new = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert_ne!(old.instance_key(), new.instance_key());
    assert!(reserve_fit_mark(&mut core, &new).claim_position());
    drop(cancelled);
    assert_programmatic_echo(&mut core, H1);
}

#[test]
fn cancelled_fit_command_cannot_mark_when_processed_late() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let (pending, cancelled) = PendingFitWriteMark::new();
    drop(pending);
    assert!(core.mark_if_idle(&window, cancelled).is_err());
    assert!(core.tracked_cloned(H1).unwrap().fit_write_marks.is_empty());
}

fn assert_programmatic_echo(core: &mut ObservationCore<Fake>, hwnd: HWND) {
    core.api.defaults_for(hwnd, 10, 100, R2);
    let changed = core.handle_win_event(WinEventKind::LocationChanged, hwnd);
    assert!(
        matches!(
            changed.as_slice(),
            [ObservationEvent::GeometryChanged {
                source: GeometrySource::Programmatic,
                ..
            }]
        ),
        "{changed:?}"
    );
    core.handle_win_event(WinEventKind::MoveSizeStart, hwnd);
    core.api.defaults_for(hwnd, 10, 100, R3);
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, hwnd);
    assert!(
        matches!(
            ended.as_slice(),
            [ObservationEvent::GeometryChanged {
                source: GeometrySource::Unknown,
                ..
            }]
        ),
        "{ended:?}"
    );
}

#[test]
fn programmatic_overlap_taints_manual_cycle() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core.mark_programmatic_write(&window));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R1)));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R2)));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    match &ended[0] {
        ObservationEvent::GeometryChanged { source, .. } => {
            assert_eq!(*source, GeometrySource::Unknown);
        }
        other => panic!("重叠周期绝不能报手动完成，实际: {other:?}"),
    }
}

#[test]
fn location_change_sources_follow_suppression_window() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core.mark_programmatic_write(&window));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R2)));
    let programmatic = core.handle_win_event(WinEventKind::LocationChanged, H1);
    assert!(matches!(
        programmatic[0],
        ObservationEvent::GeometryChanged {
            source: GeometrySource::Programmatic,
            ..
        }
    ));
    core.api.tick.set(200_000);
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R3)));
    let unknown = core.handle_win_event(WinEventKind::LocationChanged, H1);
    assert!(matches!(
        unknown[0],
        ObservationEvent::GeometryChanged {
            source: GeometrySource::Unknown,
            ..
        }
    ));
}

#[test]
fn wait_interaction_rejects_movesize_and_other_generations() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.last_input.set(Some(90_000));
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    assert_eq!(
        core.wait_interaction_state(&window),
        WaitInteractionState::Observed
    );
    assert_eq!(
        core.wait_interaction_state(&super::ObservedWindow {
            window_id: window.window_id,
            generation: 999,
            app_id: window.app_id,
        }),
        WaitInteractionState::Unknown
    );
}

#[test]
fn identity_change_at_manual_end_skips() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let _window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api
        .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWNORMAL.0, R1)));
    core.api
        .queue(H1, Ok(snap(H1, 11, 100, SW_SHOWNORMAL.0, R2)));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    assert_eq!(skip_reason(&ended), ObservationSkipReason::IdentityChanged);
}

#[test]
fn watched_process_filter_and_raw_object_filter() {
    let fake = Fake::new();
    fake.defaults_for(H1, 99, 100, R1);
    let mut core = ObservationCore::new(ObservationConfig::for_process(42), fake);
    assert!(core.handle_win_event(WinEventKind::Created, H1).is_empty());

    let fake = Fake::new();
    fake.defaults_for(H2, 10, 100, R1);
    let mut core = core_with(fake);
    let child_object = core.handle_raw_event(EVENT_OBJECT_CREATE, H2, 8, 0);
    assert!(child_object.is_empty(), "子对象通知必须过滤");
    let null_hwnd = core.handle_raw_event(EVENT_OBJECT_CREATE, HWND(std::ptr::null_mut()), 0, 0);
    assert!(null_hwnd.is_empty());
}

#[test]
fn identity_drift_at_location_change_retires_old_instance() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let first = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api.defaults_for(H1, 10, 555, R2);
    let drifted = core.handle_win_event(WinEventKind::LocationChanged, H1);
    assert_eq!(
        skip_reason(&drifted),
        ObservationSkipReason::IdentityChanged
    );
    let second = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert_eq!(second.generation, first.generation + 1);
}

#[test]
fn minimized_create_is_permission_denied() {
    let fake = Fake::new();
    fake.set_default(H1, snap(H1, 10, 100, SW_SHOWMINIMIZED.0, R1));
    fake.set_pid(H1, 10);
    let mut core = core_with(fake);
    let events = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(
        skip_reason(&events),
        ObservationSkipReason::PermissionDenied
    );
}

#[test]
fn manual_recent_input_emits_once() {
    use super::types::GuiSignals;
    for age in [0, 999, 1000] {
        for (focused, caret_visible) in [(true, true), (true, false), (false, true), (false, false)]
        {
            let fake = Fake::new();
            fake.defaults_for(H1, 10, 100, R1);
            let mut core = core_with(fake);
            first_new(&core.handle_win_event(WinEventKind::Created, H1));
            assert!(core
                .handle_win_event(WinEventKind::MoveSizeStart, H1)
                .is_empty());
            core.api.defaults_for(H1, 10, 100, R2);
            core.api.last_input.set(Some(100_000 - age));
            core.api.queue_gui(
                H1,
                Some(GuiSignals {
                    in_move_size: false,
                    focused,
                    caret_visible,
                }),
            );
            let events = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
            assert!(
                matches!(
                    events.as_slice(),
                    [ObservationEvent::ManualMoveSizeEnded {
                        rect: Some(R2),
                        source: GeometrySource::ManualCompleted,
                        ..
                    }]
                ),
                "age={age}, focus={focused}, caret={caret_visible}: {events:?}"
            );
            let duplicate = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
            assert!(!duplicate
                .iter()
                .any(|e| matches!(e, ObservationEvent::ManualMoveSizeEnded { .. })));
        }
    }
}

#[test]
fn manual_untrusted_cycles_never_emit() {
    use super::types::GuiSignals;
    use crate::window_snapshot::SnapshotError;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED;
    for case in [
        "missing_start",
        "start_snapshot_failed",
        "start_identity_changed",
        "start_invalid_rect",
        "unknown_identity",
        "duplicate_start",
        "duplicate_after_write",
        "end_identity_changed",
        "end_gone",
        "end_maximized",
        "end_invalid_rect",
        "end_no_workarea",
        "end_bad_workarea",
        "unchanged",
        "privacy",
        "elevation",
        "hidden",
        "gui_missing",
        "input_missing",
        "dragging",
    ] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
        if case == "unknown_identity" {
            core.active.get_mut(&(H1.0 as usize)).unwrap().identity = None;
        }
        if case == "start_snapshot_failed" {
            core.api.queue(H1, Err(SnapshotError::WindowGone));
        }
        if case == "start_invalid_rect" {
            core.api.queue(
                H1,
                Ok(snap(
                    H1,
                    10,
                    100,
                    SW_SHOWNORMAL.0,
                    super::tests::rect_of(0, 0, 0, 10),
                )),
            );
        }
        if case == "start_identity_changed" {
            core.api
                .queue(H1, Ok(snap(H1, 11, 100, SW_SHOWNORMAL.0, R1)));
        }
        if case != "missing_start" {
            core.handle_win_event(WinEventKind::MoveSizeStart, H1);
        }
        if case == "duplicate_after_write" {
            assert!(core.mark_programmatic_write(&window));
        }
        if case == "duplicate_start" || case == "duplicate_after_write" {
            core.handle_win_event(WinEventKind::MoveSizeStart, H1);
        }
        core.api
            .defaults_for(H1, 10, 100, if case == "unchanged" { R1 } else { R2 });
        match case {
            "end_identity_changed" => core
                .api
                .queue(H1, Ok(snap(H1, 11, 100, SW_SHOWNORMAL.0, R2))),
            "end_gone" => core.api.queue(H1, Err(SnapshotError::WindowGone)),
            "end_invalid_rect" => core.api.queue(
                H1,
                Ok(snap(
                    H1,
                    10,
                    100,
                    SW_SHOWNORMAL.0,
                    super::tests::rect_of(0, 0, 0, 10),
                )),
            ),
            "privacy" => core.api.queue_privacy(
                H1,
                crate::process_privacy::PrivacyCheckVerdict::SkippedPrivacyApp,
            ),
            "elevation" => core
                .api
                .queue_elevation(H1, Ok(crate::elevation::ElevationCheck::ProcessGone)),
            "hidden" => core.api.set_visible(H1, false),
            "end_maximized" => core
                .api
                .queue(H1, Ok(snap(H1, 10, 100, SW_SHOWMAXIMIZED.0, R2))),
            "end_no_workarea" => core.api.work_area_override.set(Some(None)),
            "end_bad_workarea" => core
                .api
                .work_area_override
                .set(Some(Some(super::tests::rect_of(0, 0, 0, 10)))),
            "gui_missing" => core.api.queue_gui(H1, None),
            "input_missing" => core.api.last_input.set(None),
            "dragging" => core.api.queue_gui(
                H1,
                Some(GuiSignals {
                    in_move_size: true,
                    focused: true,
                    caret_visible: true,
                }),
            ),
            _ => (),
        }
        let events = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ObservationEvent::ManualMoveSizeEnded { .. })),
            "{case}: {events:?}"
        );
    }
}

#[test]
fn programmatic_mark_survives_orphan_and_duplicate_end_until_expiry() {
    use super::types::GuiSignals;
    for duplicate in [false, true] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        first_new(&core.handle_win_event(WinEventKind::Created, H1));
        if duplicate {
            core.handle_win_event(WinEventKind::MoveSizeStart, H1);
            core.api.defaults_for(H1, 10, 100, R2);
            assert!(matches!(
                core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
                    .as_slice(),
                [ObservationEvent::ManualMoveSizeEnded { .. }]
            ));
        }
        let identity = snap(H1, 10, 100, SW_SHOWNORMAL.0, R1).identity;
        assert!(core.mark_programmatic_write_by_identity(&identity));
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
            ObservationSkipReason::UnknownOrigin
        );
        core.handle_win_event(WinEventKind::MoveSizeStart, H1);
        core.api.defaults_for(H1, 10, 100, R3);
        core.api.last_input.set(Some(100_000));
        core.api.queue_gui(
            H1,
            Some(GuiSignals {
                in_move_size: false,
                focused: true,
                caret_visible: true,
            }),
        );
        let protected = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
        assert!(
            matches!(
                protected.as_slice(),
                [ObservationEvent::GeometryChanged {
                    source: GeometrySource::Unknown,
                    ..
                }]
            ),
            "duplicate={duplicate}: {protected:?}"
        );
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
            ObservationSkipReason::UnknownOrigin
        );
        core.api
            .tick
            .set(100_000 + core.config.programmatic_suppress_ms + 1);
        core.handle_win_event(WinEventKind::MoveSizeStart, H1);
        core.api.defaults_for(H1, 10, 100, R1);
        let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
        assert!(
            matches!(
                ended.as_slice(),
                [ObservationEvent::ManualMoveSizeEnded { rect: Some(R1), .. }]
            ),
            "duplicate={duplicate}: {ended:?}"
        );
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
            ObservationSkipReason::UnknownOrigin
        );
    }
}

#[test]
fn manual_drag_move_only_resize_only_and_return_to_start() {
    // 任一维度偏离起点即算真实手调（纯移动/纯缩放），完整周期含中间拖动态；
    // 中途移开又回起点则终点无变化不记账，重复 End 不得复活已结束周期。
    let finals = [
        rect_of(R1.x + 60, R1.y, R1.width, R1.height),
        rect_of(R1.x, R1.y, R1.width + 80, R1.height + 40),
    ];
    for final_rect in finals {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        first_new(&core.handle_win_event(WinEventKind::Created, H1));
        assert!(core
            .handle_win_event(WinEventKind::MoveSizeStart, H1)
            .is_empty());
        core.api.defaults_for(H1, 10, 100, final_rect);
        let during = core.handle_win_event(WinEventKind::LocationChanged, H1);
        assert!(matches!(
            during.as_slice(),
            [ObservationEvent::GeometryChanged {
                source: GeometrySource::ManualInProgress,
                rect: Some(r),
                ..
            }] if *r == final_rect
        ));
        let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
        assert!(matches!(
            ended.as_slice(),
            [ObservationEvent::ManualMoveSizeEnded {
                source: GeometrySource::ManualCompleted,
                rect: Some(r),
                ..
            }] if *r == final_rect
        ));
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
            ObservationSkipReason::UnknownOrigin,
            "成功后重复 End 只报 UnknownOrigin，不得再记一次"
        );
    }
    // 中途几何变化后回到起点：结束为空事件（终点等于起点），重复 End 同上。
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R2);
    assert!(matches!(
        core.handle_win_event(WinEventKind::LocationChanged, H1)
            .as_slice(),
        [ObservationEvent::GeometryChanged {
            source: GeometrySource::ManualInProgress,
            ..
        }]
    ));
    core.api.defaults_for(H1, 10, 100, R1);
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeEnd, H1)
        .is_empty());
    assert_eq!(
        skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
        ObservationSkipReason::UnknownOrigin
    );
}

#[test]
fn programmatic_write_mid_cycle_taints_manual_end() {
    // 程序写入发生在 Start 与 End 之间（无第二次 Start）：整轮来源不可分离，
    // 终点降为 Unknown；拖动中的中间事件仍按 in_move_size 报 ManualInProgress。
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    assert!(core.mark_programmatic_write(&window));
    core.api.defaults_for(H1, 10, 100, R2);
    assert!(matches!(
        core.handle_win_event(WinEventKind::LocationChanged, H1)
            .as_slice(),
        [ObservationEvent::GeometryChanged {
            source: GeometrySource::ManualInProgress,
            rect: Some(R2),
            ..
        }]
    ));
    let ended = core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
    assert!(matches!(
        ended.as_slice(),
        [ObservationEvent::GeometryChanged {
            source: GeometrySource::Unknown,
            rect: Some(R2),
            ..
        }]
    ));
    assert_eq!(
        skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
        ObservationSkipReason::UnknownOrigin
    );
}

#[test]
fn program_echo_after_manual_end_and_protection_boundary() {
    // 手动成功后的程序回声：LocationChanged 归 Programmatic，孤立 End 不得
    // 清保护；保护恰到期（now == until）仍污染下一周期，到期后下一秒起恢复手动。
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R2);
    assert!(matches!(
        core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
            .as_slice(),
        [ObservationEvent::ManualMoveSizeEnded { rect: Some(R2), .. }]
    ));
    let until = 100_000 + core.config.programmatic_suppress_ms;
    assert!(core.mark_programmatic_write(&window));
    core.api.defaults_for(H1, 10, 100, R3);
    assert!(matches!(
        core.handle_win_event(WinEventKind::LocationChanged, H1)
            .as_slice(),
        [ObservationEvent::GeometryChanged {
            source: GeometrySource::Programmatic,
            rect: Some(R3),
            ..
        }]
    ));
    assert_eq!(
        skip_reason(&core.handle_win_event(WinEventKind::MoveSizeEnd, H1)),
        ObservationSkipReason::UnknownOrigin
    );
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R2);
    assert!(
        matches!(
            core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
                .as_slice(),
            [ObservationEvent::GeometryChanged {
                source: GeometrySource::Unknown,
                ..
            }]
        ),
        "孤立 End 后仍在保护窗内，周期须被污染"
    );
    // 恰到期边界：Start 在 until 时刻仍受护。
    core.api.tick.set(until);
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R1);
    assert!(
        matches!(
            core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
                .as_slice(),
            [ObservationEvent::GeometryChanged {
                source: GeometrySource::Unknown,
                ..
            }]
        ),
        "now == until 仍属保护窗（<= 口径）"
    );
    core.api.tick.set(until + 1);
    assert!(core
        .handle_win_event(WinEventKind::MoveSizeStart, H1)
        .is_empty());
    core.api.defaults_for(H1, 10, 100, R3);
    assert!(
        matches!(
            core.handle_win_event(WinEventKind::MoveSizeEnd, H1)
                .as_slice(),
            [ObservationEvent::ManualMoveSizeEnded { rect: Some(R3), .. }]
        ),
        "保护自然过期后下一周期恢复手动完成"
    );
}

#[path = "tests_fit_write_claim.rs"]
mod fit_write_claim;
