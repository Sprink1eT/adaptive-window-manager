//! 生命周期与门禁类测试（Fake 后端，见 `tests` 模块的替身与助手）。
use wm_core::elevation::{IntegrityLevel, ProcessPrivilege};

use super::tests::{core_with, first_new, rect_of, skip_reason, Fake, GateCaseSetup, H1, R1, R2};
use super::types::{GuiSignals, ObservationEvent, ObservationSkipReason, WinEventKind};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_snapshot::SnapshotError;

#[test]
fn new_window_appears_once_then_duplicates_skip() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let events = core.handle_win_event(WinEventKind::Created, H1);
    let window = first_new(&events);
    match &events[0] {
        ObservationEvent::NewWindowAppeared {
            gate,
            origin,
            rect,
            work_area,
            ..
        } => {
            assert_eq!(
                *origin,
                wm_core::auto_fit_policy::NewWindowOrigin::NewlyAppeared
            );
            assert_eq!(*rect, Some(R1));
            assert_eq!(*work_area, Some(rect_of(0, 0, 1920, 1040)));
            assert_ne!(gate.window_id.raw(), 0);
            assert_ne!(gate.app_id.raw(), 0);
            assert_eq!(gate.window_generation, window.generation);
        }
        _ => unreachable!(),
    }
    let duplicate = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(
        skip_reason(&duplicate),
        ObservationSkipReason::DuplicateEvent
    );
    let reshown = core.handle_win_event(WinEventKind::Shown, H1);
    assert_eq!(skip_reason(&reshown), ObservationSkipReason::DuplicateEvent);
}

#[test]
fn destroy_then_recreate_same_slot_is_new_generation() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let first = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let destroyed = core.handle_win_event(WinEventKind::Destroyed, H1);
    match &destroyed[0] {
        ObservationEvent::WindowDestroyed { window } => assert_eq!(*window, first),
        other => panic!("预期 WindowDestroyed，实际: {other:?}"),
    }
    core.api.defaults_for(H1, 10, 200, R2);
    let second = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert_eq!(second.generation, first.generation + 1);
    assert_ne!(second.window_id, first.window_id);
}

#[test]
fn stale_reference_cannot_query_mark_or_forget_a_new_observers_window() {
    use wm_core::auto_fit_policy::{WaitInteractionState, WindowId};

    let observe = || {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
        (core, window)
    };
    let (_, old) = observe();
    let (mut core, current) = observe();
    assert_eq!(old.instance_key(), current.instance_key());
    assert_ne!(old.token, current.token);
    for stale in [
        old,
        super::ObservedWindow {
            window_id: WindowId::new(2).unwrap(),
            ..current
        },
        super::ObservedWindow {
            generation: 2,
            ..current
        },
    ] {
        let state = core.wait_interaction_state(&stale);
        let marked = core.mark_if_idle(&stale, Default::default());
        let programmatic = core.mark_programmatic_write(&stale);
        core.forget(&stale);
        assert_eq!(
            (state, marked, programmatic, core.active.len()),
            (WaitInteractionState::Unknown, false, false, 1)
        );
    }
    let tracked = core.tracked_cloned(H1).unwrap();
    assert!(tracked.fit_write_marks.is_empty());
    assert_eq!(tracked.programmatic_until_ms, 0);
    assert_eq!(
        core.wait_interaction_state(&current),
        WaitInteractionState::NoInteraction
    );
    assert!(core.mark_if_idle(&current, Default::default()));
    assert!(core.mark_programmatic_write(&current));
    core.forget(&current);
    assert!(core.active.is_empty());
}

#[test]
fn recreated_slot_with_missed_destroy_is_detected_by_identity_recheck() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let first = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    core.api.defaults_for(H1, 10, 999, R2);
    let events = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(events.len(), 2, "应先退役旧实例再按新窗报告: {events:?}");
    assert!(matches!(
        events[0],
        ObservationEvent::WindowDestroyed { .. }
    ));
    let second = first_new(&events[1..]);
    assert_eq!(second.generation, first.generation + 1);
}

#[test]
fn hidden_creation_then_first_show_is_new() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.set_visible(H1, false);
    let mut core = core_with(fake);
    core.seed_baseline();
    let created = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(
        skip_reason(&created),
        ObservationSkipReason::PermissionDenied
    );
    core.api.set_visible(H1, true);
    core.api.tick.set(100_050);
    let shown = core.handle_win_event(WinEventKind::Shown, H1);
    assert!(matches!(
        shown[0],
        ObservationEvent::NewWindowAppeared {
            appeared_at_ms: 100_000,
            observed_at_ms: 100_050,
            ..
        }
    ));
    let window = first_new(&shown);
    assert_eq!(window.generation, 1);
    assert_eq!(
        skip_reason(&core.handle_win_event(WinEventKind::Shown, H1)),
        ObservationSkipReason::DuplicateEvent
    );
}

#[test]
fn hidden_candidate_rejects_interaction_or_identity_drift() {
    for case in [
        "click",
        "drag",
        "identity",
        "write",
        "app_key",
        "unknown_input",
    ] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, false);
        let mut core = core_with(fake);
        core.seed_baseline();
        core.handle_win_event(WinEventKind::Created, H1);
        match case {
            "click" => core.api.last_input.set(Some(2_000)),
            "unknown_input" => core.api.last_input.set(None),
            "app_key" => core.api.queue_app_key(
                H1,
                super::app_key_from_executable_path(r"C:\Other\Tool.exe"),
            ),
            "drag" => {
                core.handle_win_event(WinEventKind::MoveSizeStart, H1);
            }
            "identity" => core.api.defaults_for(H1, 10, 999, R1),
            "write" => {
                let id = core.active.values().next().unwrap().observed();
                core.mark_programmatic_write(&id);
            }
            _ => unreachable!(),
        }
        core.api.set_visible(H1, true);
        assert!(
            matches!(
                core.handle_win_event(WinEventKind::Shown, H1)[0],
                ObservationEvent::Skipped { .. }
            ),
            "{case}"
        );
        assert!(
            matches!(
                core.handle_win_event(WinEventKind::Shown, H1)[0],
                ObservationEvent::Skipped { .. }
            ),
            "{case} duplicate"
        );
    }
}

#[test]
fn hidden_create_privacy_or_interaction_never_grants_retry() {
    for case in ["privacy", "drag", "unknown"] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, false);
        match case {
            "privacy" => fake.queue_privacy(H1, PrivacyCheckVerdict::SkippedPrivacyApp),
            "drag" => fake.queue_gui(
                H1,
                Some(GuiSignals {
                    in_move_size: true,
                    focused: false,
                    caret_visible: false,
                }),
            ),
            "unknown" => fake.queue_gui(H1, None),
            _ => unreachable!(),
        }
        let mut core = core_with(fake);
        core.seed_baseline();
        core.handle_win_event(WinEventKind::Created, H1);
        core.api.set_visible(H1, true);
        assert!(
            matches!(
                core.handle_win_event(WinEventKind::Shown, H1)[0],
                ObservationEvent::Skipped { .. }
            ),
            "{case}"
        );
    }
}

#[test]
fn invalid_snapshot_at_create_skips_then_valid_create_still_works() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.queue(H1, Err(SnapshotError::WindowGone));
    let mut core = core_with(fake);
    let gone = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(skip_reason(&gone), ObservationSkipReason::InvalidWindow);
    assert!(matches!(
        &gone[0],
        ObservationEvent::Skipped { window: None, .. }
    ));
    let _window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
}

/// 五类门禁失败的前置布置与预期跳过原因（名称仅作断言定位）。
fn gate_failure_cases() -> Vec<(&'static str, GateCaseSetup, ObservationSkipReason)> {
    let privilege = ProcessPrivilege {
        integrity: IntegrityLevel::HIGH,
        ui_access: false,
    };
    vec![
        (
            "privacy",
            Box::new(|fake: &Fake| fake.queue_privacy(H1, PrivacyCheckVerdict::SkippedPrivacyApp)),
            ObservationSkipReason::PrivacyApp,
        ),
        (
            "privacy_unknown",
            Box::new(|fake: &Fake| {
                fake.queue_privacy(
                    H1,
                    PrivacyCheckVerdict::RefusedUnverifiable {
                        reason_code: "access_denied",
                    },
                )
            }),
            ObservationSkipReason::PrivacyUnverifiable,
        ),
        (
            "appkey",
            Box::new(|fake: &Fake| fake.queue_app_key(H1, None)),
            ObservationSkipReason::UnverifiedProcessPath,
        ),
        (
            "elevation",
            Box::new(move |fake: &Fake| {
                fake.queue_elevation(
                    H1,
                    Ok(ElevationCheck::BlockedByUipi {
                        self_privilege: privilege,
                        target_privilege: privilege,
                    }),
                )
            }),
            ObservationSkipReason::ElevationBlocked,
        ),
        (
            "elevation_unknown",
            Box::new(|fake: &Fake| {
                fake.queue_elevation(
                    H1,
                    Ok(ElevationCheck::QueryFailed {
                        api: "OpenProcess",
                        last_error: 5,
                    }),
                )
            }),
            ObservationSkipReason::ElevationUnverifiable,
        ),
    ]
}

#[test]
fn privacy_elevation_and_appkey_failures_all_skip() {
    for (name, setup, expected) in gate_failure_cases() {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        setup(&fake);
        let mut core = core_with(fake);
        let events = core.handle_win_event(WinEventKind::Created, H1);
        assert_eq!(events.len(), 1, "{name}: {events:?}");
        assert_eq!(skip_reason(&events), expected, "{name}");
    }
}

#[test]
fn interaction_gates_at_create_skip_dragging_typing_and_unknown() {
    let cases: Vec<(&str, GuiSignals, Option<u32>, ObservationSkipReason)> = vec![
        (
            "drag",
            GuiSignals {
                in_move_size: true,
                focused: false,
                caret_visible: false,
            },
            Some(1_000),
            ObservationSkipReason::UserInteractingDrag,
        ),
        (
            "typing",
            GuiSignals {
                in_move_size: false,
                focused: true,
                caret_visible: true,
            },
            Some(99_900),
            ObservationSkipReason::UserInteractingTyping,
        ),
        (
            "focused_recent_no_caret",
            GuiSignals {
                in_move_size: false,
                focused: true,
                caret_visible: false,
            },
            Some(99_900),
            ObservationSkipReason::InteractionUnknown,
        ),
    ];
    for (name, signals, last_input, expected) in cases {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.last_input.set(last_input);
        fake.queue_gui(H1, Some(signals));
        let mut core = core_with(fake);
        let events = core.handle_win_event(WinEventKind::Created, H1);
        assert_eq!(skip_reason(&events), expected, "{name}");
    }
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.queue_gui(H1, None);
    let mut core = core_with(fake);
    let events = core.handle_win_event(WinEventKind::Created, H1);
    assert_eq!(
        skip_reason(&events),
        ObservationSkipReason::InteractionUnknown,
        "gui_unknown"
    );
}

#[test]
fn hidden_only_requires_original_permission_and_input_samples() {
    for case in [
        "cloaked",
        "unknown",
        "minimized",
        "input_changed",
        "missing_input",
        "typing",
    ] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, false);
        match case {
            "cloaked" => fake.cloaked.set(Some(true)),
            "unknown" => fake.cloaked.set(None),
            "minimized" => fake.queue(
                H1,
                Ok(super::tests::snap(
                    H1,
                    10,
                    100,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINIMIZED.0,
                    R1,
                )),
            ),
            "input_changed" => fake.input_samples.borrow_mut().push_back(Some(999)),
            "missing_input" => fake.input_samples.borrow_mut().push_back(None),
            "typing" => {
                fake.last_input.set(Some(99_999));
                fake.queue_gui(
                    H1,
                    Some(GuiSignals {
                        in_move_size: false,
                        focused: true,
                        caret_visible: true,
                    }),
                );
            }
            _ => unreachable!(),
        }
        let mut core = core_with(fake);
        core.seed_baseline();
        core.handle_win_event(WinEventKind::Created, H1);
        core.api.set_visible(H1, true);
        assert!(
            matches!(
                core.handle_win_event(WinEventKind::Shown, H1)[0],
                ObservationEvent::Skipped { .. }
            ),
            "{case}"
        );
    }
}

#[test]
fn hidden_first_show_rechecks_gates_once() {
    for (case, setup, reason) in gate_failure_cases() {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, false);
        let mut core = core_with(fake);
        core.seed_baseline();
        core.handle_win_event(WinEventKind::Created, H1);
        core.api.set_visible(H1, true);
        setup(&core.api);
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::Shown, H1)),
            reason,
            "{case}"
        );
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::Shown, H1)),
            ObservationSkipReason::DuplicateEvent
        );
    }
}

#[test]
fn hidden_history_never_rearms_on_show() {
    for case in [
        "only_show",
        "destroy",
        "hidden",
        "duplicate",
        "still_hidden",
        "cloaked",
        "unknown_gui",
        "baseline",
        "unseeded",
    ] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, false);
        let mut core = core_with(fake);
        if case == "baseline" {
            core.api.top.borrow_mut().push(H1);
        }
        if case != "unseeded" {
            core.seed_baseline();
        }
        if case != "only_show" {
            core.handle_win_event(WinEventKind::Created, H1);
        }
        match case {
            "destroy" => {
                core.handle_win_event(WinEventKind::Destroyed, H1);
                core.api.defaults_for(H1, 10, 101, R1);
            }
            "hidden" => {
                core.handle_win_event(WinEventKind::Hidden, H1);
            }
            "duplicate" => {
                core.handle_win_event(WinEventKind::Created, H1);
            }
            "cloaked" => core.api.cloaked.set(Some(true)),
            "unknown_gui" => core.api.queue_gui(H1, None),
            _ => {}
        }
        core.api.set_visible(H1, case != "still_hidden");
        for _ in 0..2 {
            assert!(
                matches!(
                    core.handle_win_event(WinEventKind::Shown, H1)[0],
                    ObservationEvent::Skipped { .. }
                ),
                "{case}"
            );
            core.api.set_visible(H1, true);
        }
    }
}

#[test]
fn tray_recheck_hint_uses_the_original_instance_and_only_accepts_exact_write_echoes() {
    use crate::smart_tray::withdrawn_for_test;
    use ObservationSkipReason::{
        IdentityUnverifiable, InvalidWindow, PrivacyApp, PrivacyUnverifiable,
    };
    use WinEventKind::{Created, LocationChanged, MoveSizeEnd, MoveSizeStart, Shown};
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(Created, H1));
    let frame = [R2.x, R2.y, R2.width, R2.height];
    let area = [0, 0, 1920, 1040];
    let withdrawn = |event: &ObservationEvent| withdrawn_for_test(event, frame, area);
    assert_eq!(withdrawn(&core.handle_win_event(Shown, H1)[0]), None);

    assert!(core.mark_programmatic_write(&window));
    core.api.defaults_for(H1, 10, 100, R2);
    let echo = &core.handle_win_event(LocationChanged, H1)[0];
    assert_eq!(withdrawn(echo), None);
    assert_eq!(withdrawn_for_test(echo, [0; 4], area), Some(window));
    assert_eq!(withdrawn_for_test(echo, frame, [0; 4]), Some(window));

    core.handle_win_event(MoveSizeStart, H1);
    core.api.defaults_for(H1, 10, 100, super::tests::R3);
    assert_eq!(
        withdrawn(&core.handle_win_event(LocationChanged, H1)[0]),
        Some(window)
    );
    // 手调和自写保护重叠时只产生 Unknown，不能等 ManualMoveSizeEnded。
    assert_eq!(
        withdrawn(&core.handle_win_event(MoveSizeEnd, H1)[0]),
        Some(window)
    );
    // 若漏掉销毁，槽位漂移只产生 Skipped(IdentityChanged)。
    core.api.defaults_for(H1, 10, 555, R1);
    assert_eq!(
        withdrawn(&core.handle_win_event(LocationChanged, H1)[0]),
        Some(window)
    );
    for reason in [
        InvalidWindow,
        IdentityUnverifiable,
        PrivacyApp,
        PrivacyUnverifiable,
    ] {
        let skipped = |window| ObservationEvent::Skipped { window, reason };
        assert_eq!(withdrawn(&skipped(Some(window))), Some(window));
        assert_eq!(withdrawn(&skipped(None)), None);
    }
}
