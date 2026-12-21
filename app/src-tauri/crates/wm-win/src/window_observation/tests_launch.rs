//! WinEvent 时间戳与 Fake 状态合成轨迹。所有 API 调用均由 Fake 替代。
use super::tests::{core_with, first_new, skip_reason, Fake, H1, R1, R2};
use super::{
    GuiSignals, ObservationCore, ObservationEvent, ObservationSkipReason as Skip, WinEventKind,
};
use windows::Win32::UI::WindowsAndMessaging::{EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW};
use wm_core::auto_fit_policy::WaitInteractionState as State;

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

#[test]
fn first_show_ignores_input_changes_with_or_without_focus() {
    for input in [None, Some(99_980), Some(99_999)] {
        let mut core = setup(false, input);
        core.api.queue_gui(H1, focus(false));
        let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
        core.api.last_input.set(Some(100_001));
        core.api.tick.set(100_002);
        core.api.queue_gui(H1, focus(true));
        assert_eq!(core.wait_interaction_state(&window), State::NoInteraction);
    }
}

#[test]
fn input_in_another_window_does_not_cancel_a_first_show() {
    use super::tests::{H2, R3};
    let fake = Fake::new();
    fake.defaults_for(H2, 20, 200, R3);
    fake.top.borrow_mut().push(H2);
    let mut core = core_with(fake);
    core.seed_baseline();
    core.api.defaults_for(H1, 10, 100, R1);
    let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
    core.api.tick.set(100_002);
    core.api.last_input.set(Some(100_001));
    core.api.queue_gui(H2, focus(true));
    core.api.queue_gui(
        H1,
        Some(GuiSignals {
            in_move_size: false,
            focused: false,
            caret_visible: false,
        }),
    );
    assert_eq!(core.wait_interaction_state(&window), State::NoInteraction);
    let (pending, marker) = super::PendingFitWriteMark::new();
    core.mark_if_idle(&window, marker).unwrap();
    core.handle_win_event(WinEventKind::MoveSizeStart, H2);
    assert!(pending.claim_position());
}

#[test]
fn first_show_create_and_show_use_inclusive_system_event_cutoff() {
    for elapsed in [249, 250, 251] {
        for hidden in [false, true] {
            let mut core = setup(hidden, None);
            let event = if hidden {
                core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950);
                core.api.set_visible(H1, true);
                EVENT_OBJECT_SHOW
            } else {
                EVENT_OBJECT_CREATE
            };
            core.api.tick.set(100_010 + elapsed);
            let events = core.timed_event(event, H1, 0, 0, 100_010);
            if elapsed <= 250 {
                let window = first_new(&events);
                assert_eq!(core.wait_interaction_state(&window), State::NoInteraction);
                core.api.tick.set(100_261);
                assert_eq!(core.wait_interaction_state(&window), State::Unknown);
            } else {
                assert_eq!(skip_reason(&events), Skip::FirstShowDeadline);
            }
            assert_eq!(
                skip_reason(&core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, 100_259)),
                Skip::DuplicateEvent
            );
        }
    }
}

#[test]
fn first_show_latches_movesize_and_geometry_changes() {
    for case in [
        "drag",
        "orphan_end",
        "location",
        "missing_snapshot",
        "unreported_location",
        "queued_return",
        "live_drag",
    ] {
        let mut core = setup(false, None);
        let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
        match case {
            "drag" => {
                core.handle_win_event(WinEventKind::MoveSizeStart, H1);
                core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
            }
            "orphan_end" => {
                core.handle_win_event(WinEventKind::MoveSizeEnd, H1);
            }
            "location" => {
                core.api.defaults_for(H1, 10, 100, R2);
                core.handle_win_event(WinEventKind::LocationChanged, H1);
                core.api.defaults_for(H1, 10, 100, R1);
                core.handle_win_event(WinEventKind::LocationChanged, H1);
            }
            "missing_snapshot" => {
                core.api
                    .queue(H1, Err(crate::window_snapshot::SnapshotError::WindowGone));
                core.handle_win_event(WinEventKind::LocationChanged, H1);
            }
            "unreported_location" => core.api.defaults_for(H1, 10, 100, R2),
            "queued_return" => {
                core.timed_event(
                    windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_LOCATIONCHANGE,
                    H1,
                    0,
                    0,
                    99_990,
                );
            }
            "live_drag" => core.api.queue_gui(
                H1,
                Some(GuiSignals {
                    in_move_size: true,
                    focused: false,
                    caret_visible: false,
                }),
            ),
            _ => unreachable!(),
        }
        let (_pending, cancelled) = super::PendingFitWriteMark::new();
        let code = core.mark_if_idle(&window, cancelled).unwrap_err().code();
        let expected = match case {
            "unreported_location" => "first_show_geometry",
            "live_drag" => "first_show_move_size",
            "missing_snapshot" => "interaction_unknown",
            _ => "first_show_layout_event",
        };
        assert_eq!(code, expected, "{case}");
        assert!(core.tracked_cloned(H1).unwrap().fit_write_marks.is_empty());
    }
}

#[test]
fn first_show_hidden_candidate_fails_closed_and_consumes_eligibility() {
    for (case, expected) in [
        ("missing_stamp", Skip::UnknownOrigin),
        ("old_show", Skip::UnknownOrigin),
        ("reused_slot", Skip::IdentityChanged),
        ("lost_identity", Skip::InvalidWindow),
        ("lost_gui", Skip::InteractionUnknown),
        ("lost_geometry", Skip::FirstShowGeometry),
        ("lost_permission", Skip::PermissionUnknown),
    ] {
        let mut core = setup(true, None);
        core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950);
        core.api.set_visible(H1, true);
        let mut stamp = 99_980;
        match case {
            "missing_stamp" => stamp = 0,
            "old_show" => stamp = 99_949,
            "reused_slot" => core.api.defaults_for(H1, 10, 101, R1),
            "lost_identity" => core
                .api
                .queue(H1, Err(crate::window_snapshot::SnapshotError::WindowGone)),
            "lost_gui" => core.api.queue_gui(H1, None),
            "lost_geometry" => core.api.work_area_override.set(Some(None)),
            "lost_permission" => core.api.cloaked.set(None),
            _ => unreachable!(),
        }
        assert_eq!(
            skip_reason(&core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, stamp)),
            expected,
            "{case}"
        );
        assert_eq!(
            skip_reason(&core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, 99_990)),
            Skip::DuplicateEvent
        );
    }
}

#[test]
fn first_show_wrap_and_slow_hidden_start_keep_create_and_show_separate() {
    let mut core = setup(true, None);
    let now = (1_u64 << 32) + 30;
    core.api.tick.set(now);
    core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 10);
    core.api.tick.set(now + 40_000);
    core.api.set_visible(H1, true);
    let events = core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, 40_020);
    assert!(
        matches!(events.as_slice(), [ObservationEvent::NewWindowAppeared {
        created_at_ms, appeared_at_ms, ..
    }] if *created_at_ms == now - 20 && *appeared_at_ms == now + 39_990)
    );
}

#[test]
fn first_show_cannot_be_restarted_by_hide_and_reshow_or_duplicate_create() {
    for invalidation in [WinEventKind::Hidden, WinEventKind::Created] {
        let mut core = setup(false, None);
        let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
        assert_eq!(
            skip_reason(&core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, 99_990)),
            Skip::DuplicateEvent
        );
        assert_eq!(core.wait_interaction_state(&window), State::NoInteraction);
        core.handle_win_event(invalidation, H1);
        core.api.tick.set(100_300);
        let events = core.timed_event(EVENT_OBJECT_SHOW, H1, 0, 0, 100_299);
        assert!(matches!(
            events.as_slice(),
            [ObservationEvent::Skipped { .. }]
        ));
        assert_eq!(core.wait_interaction_state(&window), State::Unknown);
    }
}
