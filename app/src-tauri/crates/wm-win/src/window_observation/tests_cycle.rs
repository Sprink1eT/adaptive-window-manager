//! 手动周期、等待期交互与过滤类测试（Fake 后端，见 `tests` 模块的替身与助手）。
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, SW_SHOWMINIMIZED, SW_SHOWNORMAL,
};
use wm_core::auto_fit_policy::{GeometrySource, WaitInteractionState};

use super::core::ObservationCore;
use super::tests::{core_with, first_new, skip_reason, snap, Fake, H1, H2, R1, R2, R3};
use super::types::{ObservationEvent, ObservationSkipReason, WinEventKind};
use super::ObservationConfig;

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
fn wait_interaction_tracks_tick_advance_and_movesize() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.last_input.set(Some(90_000));
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    assert_eq!(
        core.wait_interaction_state(&window),
        WaitInteractionState::NoInteraction
    );
    core.api.last_input.set(Some(90_500));
    assert_eq!(
        core.wait_interaction_state(&window),
        WaitInteractionState::Observed
    );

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
