use super::tests::{core_with, Fake, H1, R1};
use super::{GuiSignals, ObservationEvent, WinEventKind};

#[test]
fn launch_click_before_hidden_create_survives_first_focus_once() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.set_visible(H1, false);
    fake.last_input.set(Some(99_850));
    let mut core = core_with(fake);
    core.seed_baseline();
    core.timed_event(
        windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE,
        H1,
        0,
        0,
        99_980,
    );
    core.api.set_visible(H1, true);
    core.api.queue_gui(
        H1,
        Some(GuiSignals {
            in_move_size: false,
            focused: true,
            caret_visible: false,
        }),
    );
    let mut events = core.handle_win_event(WinEventKind::Shown, H1);
    core.api.tick.set(101_000);
    events.extend(core.poll_launches());
    events.extend(core.handle_win_event(WinEventKind::Shown, H1));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ObservationEvent::NewWindowAppeared { .. }))
            .count(),
        1,
        "{events:?}"
    );
}

use super::tests::{first_new, skip_reason};
use super::{ObservationCore, ObservationSkipReason as Skip};
use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE;
use wm_core::auto_fit_policy::WaitInteractionState;

fn setup(hidden: bool, input: Option<u32>) -> ObservationCore<Fake> {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.set_visible(H1, !hidden);
    fake.last_input.set(input);
    let mut core = core_with(fake);
    core.seed_baseline();
    core
}

fn focus(caret_visible: bool) -> Option<GuiSignals> {
    Some(GuiSignals {
        in_move_size: false,
        focused: true,
        caret_visible,
    })
}

#[test]
fn visible_create_waits_even_if_focus_arrives_only_at_probe() {
    for initial in [None, Some(false), Some(true)] {
        let mut core = setup(false, Some(99_850));
        if let Some(caret) = initial {
            core.api.queue_gui(H1, focus(caret));
        }
        assert!(core
            .timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980)
            .is_empty());
        assert!(core.timer_needed);
        core.api.tick.set(100_849);
        assert!(core.poll_launches().is_empty());
        core.api.tick.set(100_850);
        core.api.queue_gui(H1, focus(true));
        let events = core.poll_launches();
        assert!(matches!(
            events.as_slice(),
            [ObservationEvent::NewWindowAppeared {
                appeared_at_ms: 99_980,
                observed_at_ms: 100_850,
                ..
            }]
        ));
        let window = first_new(&events);
        assert_eq!(
            core.wait_interaction_state(&window),
            WaitInteractionState::NoInteraction
        );
        core.api.last_input.set(Some(100_851));
        assert_eq!(
            core.wait_interaction_state(&window),
            WaitInteractionState::Observed
        );
        assert!(!core.timer_needed);
        assert!(core.poll_launches().is_empty());
        assert_eq!(
            skip_reason(&core.handle_win_event(WinEventKind::Shown, H1)),
            Skip::DuplicateEvent
        );
    }
}

#[test]
fn uncertain_or_post_create_input_never_gains_a_retry() {
    for (stamp, tick) in [
        (0, Some(99_900)),
        (99_950, None),
        (99_950, Some(99_950)),
        (99_950, Some(99_960)),
        (100_050, Some(99_950)),
        (99_950, Some(u32::MAX - 50)),
        (99_950, Some(100_050)),
    ] {
        let mut core = setup(false, tick);
        core.api.queue_gui(H1, focus(false));
        assert_eq!(
            skip_reason(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, stamp)),
            Skip::InteractionUnknown
        );
        assert!(!core.timer_needed);
        core.api.tick.set(102_000);
        assert!(core.poll_launches().is_empty());
    }
}

#[test]
fn wait_is_one_shot_and_rechecks_every_gate() {
    for hidden in [true, false] {
        for case in [
            "input",
            "lost",
            "drag",
            "orphan",
            "hide",
            "destroy",
            "duplicate",
            "role",
            "identity",
            "privacy",
            "cloak",
            "gui",
            "timer",
            "marked",
            "key",
        ] {
            let mut core = setup(hidden, Some(99_850));
            core.api.queue_gui(H1, focus(true));
            assert!(core
                .timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950)
                .is_empty());
            if hidden {
                core.api.set_visible(H1, true);
                assert!(core.handle_win_event(WinEventKind::Shown, H1).is_empty());
            }
            match case {
                "input" => core.api.last_input.set(Some(100_001)),
                "lost" => core.api.last_input.set(None),
                "orphan" => {
                    core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
                }
                "drag" => {
                    core.handle_win_event(WinEventKind::MoveSizeStart, H1);
                    core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
                }
                "hide" => {
                    core.handle_win_event(WinEventKind::Hidden, H1);
                }
                "destroy" => {
                    core.handle_win_event(WinEventKind::Destroyed, H1);
                }
                "duplicate" => {
                    core.handle_win_event(WinEventKind::Created, H1);
                }
                "role" => {
                    core.api.roles.borrow_mut().insert(1, (Some(0), Some(1)));
                }
                "identity" => core.api.defaults_for(H1, 10, 101, R1),
                "privacy" => core.api.queue_privacy(
                    H1,
                    crate::process_privacy::PrivacyCheckVerdict::SkippedPrivacyApp,
                ),
                "cloak" => core.api.cloaked.set(Some(true)),
                "gui" => core.api.queue_gui(H1, None),
                "timer" => core.cancel_launches(),
                "marked" => {
                    let window = core.tracked_cloned(H1).unwrap().observed();
                    assert!(core.mark_programmatic_write(&window));
                }
                "key" => core.api.queue_app_key(
                    H1,
                    Some(super::AppKey {
                        text: "different".into(),
                        legacy: None,
                    }),
                ),
                _ => unreachable!(),
            }
            core.api.tick.set(102_000);
            let events = core.poll_launches();
            if matches!(case, "input" | "lost" | "drag") {
                assert_eq!(skip_reason(&events), Skip::InteractionUnknown);
            }
            for event in events
                .into_iter()
                .chain(core.handle_win_event(WinEventKind::Shown, H1))
                .chain(core.poll_launches())
            {
                assert!(
                    !matches!(event, ObservationEvent::NewWindowAppeared { .. }),
                    "{case}, hidden={hidden}"
                );
            }
        }
    }
}

#[test]
fn clock_wrap_and_slow_first_show_preserve_original_baseline() {
    let mut core = setup(true, Some(u32::MAX - 100));
    let now = (1u64 << 32) + 30;
    core.api.tick.set(now);
    assert!(core
        .timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 10)
        .is_empty());
    core.api.tick.set(now + 1500);
    assert!(core.poll_launches().is_empty());
    assert!(!core.timer_needed);
    core.api.set_visible(H1, true);
    assert!(
        matches!(core.handle_win_event(WinEventKind::Shown,H1).as_slice(), [ObservationEvent::NewWindowAppeared { appeared_at_ms,.. }] if *appeared_at_ms==now-20)
    );
}

#[test]
fn old_input_does_not_delay_a_ready_window() {
    let mut core = setup(false, Some(99_000));
    first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_999));
    assert!(!core.timer_needed);
}

#[test]
fn hide_or_duplicate_revokes_candidate_already_queued() {
    for kind in [WinEventKind::Hidden, WinEventKind::Created] {
        let mut core = setup(false, Some(99_850));
        core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950);
        core.api.tick.set(101_000);
        let window = first_new(&core.poll_launches());
        core.handle_win_event(kind, H1);
        core.handle_win_event(WinEventKind::Shown, H1);
        assert_eq!(
            core.wait_interaction_state(&window),
            WaitInteractionState::Unknown
        );
    }
}

#[test]
fn callback_queue_does_not_restart_the_grace_period() {
    let mut core = setup(false, Some(10_000));
    let events = core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 60_000);
    assert!(matches!(
        events.as_slice(),
        [ObservationEvent::NewWindowAppeared {
            appeared_at_ms: 60_000,
            observed_at_ms: 100_000,
            ..
        }]
    ));
}

#[test]
fn regressing_input_cannot_mask_an_intermediate_change() {
    for hidden in [false, true] {
        let mut core = setup(hidden, Some(99_850));
        core.api
            .input_samples
            .borrow_mut()
            .extend([Some(99_850), Some(99_990), Some(99_850)]);
        let events = core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980);
        assert_eq!(skip_reason(&events), Skip::InteractionUnknown);
        assert!(!core.timer_needed);
    }
}

#[test]
fn final_input_change_never_taints_manual_geometry() {
    let mut core = setup(false, Some(98_500));
    let w = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950));
    assert_eq!(
        core.wait_interaction_state(&w),
        WaitInteractionState::NoInteraction
    );
    core.api.last_input.set(Some(100_000));
    let (_pending, cancelled) = super::PendingFitWriteMark::new();
    assert!(!core.mark_if_idle(&w, cancelled));
    assert!(core.tracked_cloned(H1).unwrap().fit_write_marks.is_empty());
    assert_eq!(core.tracked_cloned(H1).unwrap().programmatic_until_ms, 0);
}

#[test]
fn first_show_visible_create_with_recent_input_is_immediate() {
    let mut core = setup(false, Some(99_970));
    core.api.queue_gui(H1, focus(true));
    first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
}

#[test]
fn first_show_hidden_create_ignores_input_until_show() {
    let mut core = setup(true, Some(99_900));
    core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950);
    core.api.tick.set(101_002);
    core.api.last_input.set(Some(100_999));
    core.api.set_visible(H1, true);
    core.api.queue_gui(H1, focus(true));
    let events = core.timed_event(
        windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_SHOW,
        H1,
        0,
        0,
        101_000,
    );
    assert!(
        matches!(
            events.as_slice(),
            [ObservationEvent::NewWindowAppeared {
                appeared_at_ms: 101_000,
                ..
            }]
        ),
        "{events:?}"
    );
}
