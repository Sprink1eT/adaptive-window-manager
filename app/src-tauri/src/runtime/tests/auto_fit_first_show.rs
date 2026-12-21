use super::*;

#[test]
fn movement_after_policy_check_cancels_pending_undo_with_reason() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 196).unwrap();
    let count = std::cell::Cell::new(0);
    runtime.auto_fit_prewrite_with(pending, || {
        count.set(count.get() + 1);
        if count.get() == 1 {
            WaitInteractionState::NoInteraction
        } else {
            WaitInteractionState::Observed
        }
    });
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = runtime.undo_state_ipc().unwrap();
    assert_eq!(undo.history_depth, 0);
    assert_eq!(undo.active_item_count, 0);
    assert!(rig.windows.state.lock().unwrap().mark_calls.is_empty());
    assert!(rig.logger.contains("reason=user_interacting"));
    assert!(!rig.logger.contains("interaction_unknown"));
}

#[test]
fn final_rejection_preserves_the_observers_reason_without_writing() {
    for reason in [
        "first_show_geometry",
        "first_show_move_size",
        "first_show_layout_event",
        "first_show_deadline",
        "interaction_unknown",
    ] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let pending = discover(&runtime, 196).unwrap();
        runtime.auto_fit_prewrite_checked::<fn() -> bool, fn(bool)>(
            pending,
            || WaitInteractionState::NoInteraction,
            |_| Err(reason),
        );
        assert!(rig.logger.contains(&format!("reason={reason}")));
        assert!(rig
            .windows
            .state
            .lock()
            .unwrap()
            .write_no_restore_calls
            .is_empty());
        let undo = runtime.undo_state_ipc().unwrap();
        assert_eq!((undo.history_depth, undo.active_item_count), (0, 0));
    }
}

#[test]
fn first_show_deadline_applies_after_final_mark_wait() {
    for (elapsed, writes) in [(249, true), (250, true), (251, false)] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let mut pending = discover(&runtime, 207).unwrap();
        pending.first_show = Some(crate::runtime::auto_fit::discover::FirstShowFit {
            visible_at: 950,
            rect: rect(50, 50, 400, 300),
        });
        runtime.auto_fit_prewrite_checked(
            pending,
            || WaitInteractionState::NoInteraction,
            |_| {
                rig.windows.state.lock().unwrap().tick = 950 + elapsed;
                Ok((|| true, |_: bool| {}))
            },
        );
        assert_eq!(
            rig.windows
                .state
                .lock()
                .unwrap()
                .write_no_restore_calls
                .len(),
            usize::from(writes),
            "elapsed={elapsed}"
        );
        assert_eq!(
            runtime.undo_state_ipc().unwrap().history_depth,
            u32::from(writes)
        );
    }
}

#[test]
fn first_show_deadline_applies_inside_window_backend() {
    use super::super::window_fake::RestoreGate;
    use std::time::Duration;

    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let mut pending = discover(&runtime, 208).unwrap();
    pending.first_show = Some(crate::runtime::auto_fit::discover::FirstShowFit {
        visible_at: 950,
        rect: rect(50, 50, 400, 300),
    });
    let write_gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().write_gate = Some(write_gate.clone());
    std::thread::scope(|scope| {
        let writing =
            scope.spawn(|| runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction));
        let entered = write_gate.wait_entered(Duration::from_secs(5));
        rig.windows.state.lock().unwrap().tick = 1201;
        write_gate.release();
        writing.join().unwrap();
        assert!(entered, "应已通过写前标记并进入 Fake 窗口后端");
    });
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert_eq!(runtime.undo_state_ipc().unwrap().history_depth, 0);
}

#[test]
fn first_show_requires_unchanged_geometry_at_probe_and_snapshot() {
    for missing_probe in [true, false] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let mut pending = discover(&runtime, 209).unwrap();
        pending.first_show = Some(crate::runtime::auto_fit::discover::FirstShowFit {
            visible_at: 950,
            rect: rect(50, 50, 400, 300),
        });
        {
            let mut state = rig.windows.state.lock().unwrap();
            if missing_probe {
                state.probe_result.as_mut().unwrap().rect = None;
            } else {
                state.by_identity.get_mut(&7).unwrap().pre_visible = Some(rect(51, 50, 400, 300));
            }
        }
        runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
        assert!(rig
            .windows
            .state
            .lock()
            .unwrap()
            .write_no_restore_calls
            .is_empty());
        assert_eq!(runtime.undo_state_ipc().unwrap().history_depth, 0);
    }
}

#[test]
fn first_show_of_long_hidden_create_uses_show_time_but_keeps_pause_watermark() {
    use crate::runtime::auto_fit::discover::FirstShowFit;
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    rig.windows.state.lock().unwrap().tick = 40_010;
    let (_, generation) = runtime.auto_fit_switch();
    let discover = |serial| {
        runtime.auto_fit_discover_from_source(
            generation,
            gate(serial),
            NewWindowOrigin::NewlyAppeared,
            500,
            40_005,
            FakeIdentity(7),
            Some(APP_KEY.to_owned()),
            Some(FirstShowFit {
                visible_at: 40_000,
                rect: rect(50, 50, 400, 300),
            }),
        )
    };
    assert!(discover(210).is_some(), "隐藏时长不能耗掉首显机会");
    assert!(runtime.toggle_pause());
    assert!(runtime.toggle_pause());
    assert!(discover(211).is_none(), "首显不能绕过 CREATE 的恢复水位");
}

#[test]
fn revoked_after_mark_cancels_undo_and_attempted_failure_keeps_it() {
    use std::cell::Cell;
    for authorized in [false, true] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let mut pending = discover(&runtime, 207).unwrap();
        pending.first_show = Some(crate::runtime::auto_fit::discover::FirstShowFit {
            visible_at: 950,
            rect: rect(50, 50, 400, 300),
        });
        {
            let mut state = rig.windows.state.lock().unwrap();
            state.write_summary.counts_as_affected = true;
            state.write_summary.outcome_kind = "failed_after_write".to_owned();
            state.write_summary.reason_code = "readback_failed".to_owned();
        }
        let finished = Cell::new(None);
        let claims = Cell::new(0);
        runtime.auto_fit_prewrite_checked(
            pending,
            || WaitInteractionState::NoInteraction,
            |_| {
                Ok((
                    || {
                        claims.set(claims.get() + 1);
                        authorized
                    },
                    |affected| finished.set(Some(affected)),
                ))
            },
        );
        assert_eq!(claims.get(), 1);
        assert_eq!(finished.get(), Some(authorized));
        assert_eq!(
            runtime.undo_state_ipc().unwrap().history_depth,
            u32::from(authorized)
        );
        assert_eq!(
            rig.windows
                .state
                .lock()
                .unwrap()
                .write_no_restore_calls
                .len(),
            usize::from(authorized)
        );
        if !authorized {
            assert!(rig.logger.contains("interaction_unknown"));
            assert_eq!(runtime.undo_state_ipc().unwrap().active_item_count, 0);
        }
    }
}
