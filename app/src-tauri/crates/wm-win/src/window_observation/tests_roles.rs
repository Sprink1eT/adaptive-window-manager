//! 预先指定主窗。所有窗口同 PID、线程、创建时间和应用键，不能靠这些区分角色。
use super::tests::{core_with, snap, Fake, H1, H2, R1, R2, R3};
use super::types::{GuiSignals, ObservationEvent, WinEventKind::*};
use super::{AppKey, ObservationCore};
use crate::window_snapshot::SnapshotError;
use crate::window_write::{
    test_support::{CollectLogger, Fake as Writer},
    write_auto_fit_with_api, FailedStage, WriteOutcome,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::WS_CHILD;
use wm_core::auto_fit_policy::*;

const MAIN: HWND = H1;
const CHILD: HWND = H2;
const OWNED: HWND = HWND(std::ptr::without_provenance_mut(3));
const UNKNOWN: HWND = HWND(std::ptr::without_provenance_mut(4));
const ORDER: [HWND; 4] = [MAIN, CHILD, OWNED, UNKNOWN];
const REVERSE: [HWND; 4] = [UNKNOWN, OWNED, CHILD, MAIN];
const TOP: (Option<u32>, Option<isize>) = (Some(0), Some(0));

fn setup(age: u32) -> (ObservationCore<Fake>, AutoFitPolicy, AppId) {
    let fake = Fake::new();
    let key = AppKey {
        text: "app_shared".into(),
        legacy: None,
    };
    for h in ORDER {
        fake.defaults_for(h, 10, 100, R1);
        for _ in 0..5 {
            fake.queue_app_key(h, Some(key.clone()));
        }
    }
    fake.roles.borrow_mut().extend([
        (1, TOP),
        (2, (Some(WS_CHILD.0), Some(1))),
        (3, (Some(0), Some(1))),
        (4, (None, Some(0))),
    ]);
    fake.last_input.set(Some(100_000 - age));
    for _ in 0..4 {
        fake.queue_gui(
            MAIN,
            Some(GuiSignals {
                focused: true,
                caret_visible: true,
                in_move_size: false,
            }),
        );
    }
    let mut core = core_with(fake);
    core.seed_baseline();
    let mut policy = AutoFitPolicy::new(500).unwrap();
    policy.record_manual_geometry(ManualGeometryObservation {
        gate: super::gate::make_gate(WindowId::new(99).unwrap(), 1, key.app_id()),
        rect: R2,
        display_state: DisplayState::Normal,
        source: GeometrySource::ManualCompleted,
    });
    assert_eq!(policy.cached_geometry(key.app_id()), Some(R2));
    (core, policy, key.app_id())
}

fn dispatch(
    core: &ObservationCore<Fake>,
    policy: &mut AutoFitPolicy,
    event: ObservationEvent,
    writer: &Writer,
) {
    let ObservationEvent::NewWindowAppeared {
        window,
        identity,
        gate,
        origin,
        appeared_at_ms,
        observed_at_ms,
        ..
    } = event
    else {
        return;
    };
    let DiscoveryDecision::Propose { candidate, .. } =
        policy.discover_new_window(DiscoveryObservation {
            gate,
            origin,
            appeared_at_ms,
            observed_at_ms,
            switch_enabled: true,
            switch_generation: 1,
        })
    else {
        panic!("共享缓存应命中")
    };
    let h = identity.hwnd();
    let build = core
        .try_build_gate(h, Some(&identity), false)
        .result
        .unwrap();
    let PreWriteDecision::Approved { target_rect } = policy.verify_before_write(
        candidate,
        PreWriteObservation {
            gate: super::gate::make_gate(window.window_id, window.generation, build.app_id),
            wait_interaction: core.wait_interaction_state(&window),
            now_ms: observed_at_ms,
            switch_enabled: true,
            switch_generation: 1,
        },
    ) else {
        panic!("写前复核未通过")
    };
    writer
        .roles
        .borrow_mut()
        .extend([core.api.roles.borrow()[&(h.0 as usize)]; 2]);
    writer
        .snapshots
        .borrow_mut()
        .extend([Ok(snap(h, 10, 100, 1, R1)), Ok(snap(h, 10, 100, 1, R2))]);
    let before = snap(h, 10, 100, 1, R1);
    assert_eq!(before.identity, identity);
    let outcome = write_auto_fit_with_api(writer, &before, target_rect, &CollectLogger::default());
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: R2,
            changed: true
        }
    );
}

#[test]
fn same_process_roles_and_input_boundary() {
    for age in [999, 1000, 1001] {
        for creates in [ORDER, REVERSE] {
            for shows in [ORDER, REVERSE] {
                for hidden in [false, true] {
                    let (mut core, mut policy, _) = setup(age);
                    let writer = Writer::default();
                    for (kind, order) in [(Created, creates), (Shown, shows)] {
                        for h in order {
                            core.api.set_visible(h, !hidden || kind == Shown);
                            for event in core.handle_win_event(kind, h) {
                                if matches!(event, ObservationEvent::NewWindowAppeared { .. }) {
                                    assert_eq!(h, MAIN);
                                    assert_eq!(kind, if hidden { Shown } else { Created });
                                }
                                dispatch(&core, &mut policy, event, &writer);
                            }
                        }
                    }
                    let count = usize::from(age >= 1000);
                    assert_eq!(
                        *writer.targets.borrow(),
                        vec![MAIN; count],
                        "age={age} hidden={hidden}"
                    );
                    assert_eq!(*writer.set_outers.borrow(), vec![R2; count]);
                }
            }
        }
    }
}

#[test]
fn only_main_can_update_shared_manual_cache() {
    let (mut core, mut policy, app) = setup(999);
    for h in REVERSE {
        core.handle_win_event(Created, h);
        core.handle_win_event(MoveSizeStart, h);
        core.api.defaults_for(h, 10, 100, R3);
        for e in core.handle_win_event(MoveSizeEnd, h) {
            if let ObservationEvent::ManualMoveSizeEnded {
                gate,
                source,
                rect: Some(rect),
                display_state,
                ..
            } = e
            {
                assert_eq!(h, MAIN, "非主窗不得向存储层发出完成事件");
                policy.record_manual_geometry(ManualGeometryObservation {
                    gate,
                    source,
                    rect,
                    display_state,
                });
            }
        }
        assert_eq!(
            policy.cached_geometry(app),
            Some(if h == MAIN { R3 } else { R2 })
        );
    }
}

#[test]
fn recheck_role_and_identity_at_each_set() {
    check_set(false);
}

#[test]
fn recheck_after_first_write_without_retry() {
    check_set(true);
}

#[test]
fn show_before_create_cannot_claim_a_new_window() {
    for age in [999, 1000, 1001] {
        let (mut core, mut policy, _) = setup(age);
        let writer = Writer::default();
        for (kind, order) in [(Shown, REVERSE), (Created, ORDER), (Shown, ORDER)] {
            for h in order {
                for e in core.handle_win_event(kind, h) {
                    dispatch(&core, &mut policy, e, &writer);
                }
            }
        }
        assert!(writer.targets.borrow().is_empty());
    }
}

#[test]
fn first_show_rechecks_role_and_consumes_eligibility() {
    for role in [
        (Some(WS_CHILD.0), Some(0)),
        (Some(0), Some(1)),
        (None, Some(0)),
        (Some(0), None),
    ] {
        let (mut core, _, _) = setup(1001);
        core.api.set_visible(MAIN, false);
        core.handle_win_event(Created, MAIN);
        core.api.set_visible(MAIN, true);
        for current in [role, TOP] {
            core.api.roles.borrow_mut().insert(1, current);
            assert!(matches!(
                core.handle_win_event(Shown, MAIN).as_slice(),
                [ObservationEvent::Skipped { .. }]
            ));
        }
    }
}

fn check_set(after_write: bool) {
    for role in [
        TOP,
        (Some(WS_CHILD.0), Some(0)),
        (Some(0), Some(1)),
        (None, Some(0)),
        (Some(0), None),
    ] {
        let before = snap(MAIN, 10, 100, 1, R1);
        let writer = Writer::with_snapshots(vec![
            Ok(before),
            Ok(snap(MAIN, 10, 100, 1, R3)),
            Ok(snap(MAIN, 10, 100, 1, R2)),
        ]);
        if after_write {
            writer.roles.borrow_mut().push_back(TOP);
        }
        writer.roles.borrow_mut().push_back(role);
        if role == TOP {
            // 初始准备通过。模拟写后漂移时，让首写前和首写回读的核验先通过。
            writer
                .verify_results
                .borrow_mut()
                .extend(vec![Ok(()); if after_write { 3 } else { 1 }]);
            writer
                .verify_results
                .borrow_mut()
                .push_back(Err(SnapshotError::IdentityMismatch));
        }
        verify_undo(&writer, before, after_write, role == TOP);
    }
}

fn verify_undo(
    writer: &Writer,
    before: crate::window_snapshot::WindowSnapshot,
    after_write: bool,
    identity_changed: bool,
) {
    let mut undo = wm_core::undo_history::UndoHistory::new(1).unwrap();
    let token = undo.begin().unwrap();
    undo.record(&token, before.identity, before).unwrap();
    let result = write_auto_fit_with_api(writer, &before, R2, &CollectLogger::default());
    assert_eq!(
        *writer.targets.borrow(),
        vec![MAIN; usize::from(after_write)]
    );
    assert_eq!(result.counts_as_affected(), after_write);
    assert_eq!(
        result.reason_code(),
        if identity_changed {
            "identity_mismatch"
        } else {
            "unverified_top_level"
        }
    );
    if result.counts_as_affected() {
        undo.commit(&token, &[before.identity]).unwrap();
        undo.undo().unwrap();
        let (_, key, original) = undo.next_item().unwrap();
        assert_eq!((*key, *original), (before.identity, before));
    } else {
        undo.cancel(&token).unwrap();
        assert!(undo.is_empty());
    }
    if after_write {
        assert!(matches!(
            result,
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterWrite,
                actual: None,
                ..
            }
        ));
    } else {
        assert!(matches!(result, WriteOutcome::Rejected { .. }));
    }
}
