//! 覆盖同代首显写入资格撤销与位置调用边界。

use super::*;

#[test]
fn consumed_drag_after_mark_revokes_position_claim() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let pending = reserve_fit_mark(&mut core, &window);
    core.handle_win_event(WinEventKind::MoveSizeStart, H1);
    assert_position_refused(&core, &pending);
}

#[test]
fn consumed_location_round_trip_after_mark_revokes_position_claim() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let window = first_new(&core.timed_event(
        windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE,
        H1,
        0,
        0,
        99_980,
    ));
    let pending = reserve_fit_mark(&mut core, &window);
    for (stamp, rect) in [(99_990, R2), (99_991, R1)] {
        core.api.defaults_for(H1, 10, 100, rect);
        core.timed_event(
            windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_LOCATIONCHANGE,
            H1,
            0,
            0,
            stamp,
        );
    }
    assert_position_refused(&core, &pending);
}

#[test]
fn later_location_revokes_before_snapshot_can_block() {
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_CREATE, EVENT_OBJECT_LOCATIONCHANGE,
    };
    for stamp in [99_990, 0] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
        let pending = reserve_fit_mark(&mut core, &window);
        let claim = pending.position_claim();
        // 模拟写线程恰在观察线程读取 DWM 快照时领取，窗口已经移回原位。
        core.api.on_snapshot.set(Some(Box::new(move || {
            assert!(!claim(), "stamp={stamp}");
        })));
        core.timed_event(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, stamp);
        assert!(core.api.on_snapshot.take().is_none());
        assert_position_refused(&core, &pending);
    }
}

#[test]
fn same_tick_layout_must_be_verified_before_claim_and_cannot_revive_a_cancelled_mark() {
    use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_LOCATIONCHANGE;
    for kind in ["moved", "minimized", "cancelled"] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        let mut core = core_with(fake);
        let window = first_new(&core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_980));
        let pending = reserve_fit_mark(&mut core, &window);
        let pending = std::rc::Rc::new(pending);
        let during = pending.clone();
        let (show, rect) = match kind {
            "moved" => (SW_SHOWNORMAL.0, R2),
            "minimized" => (SW_SHOWMINIMIZED.0, R1),
            _ => (SW_SHOWNORMAL.0, R1),
        };
        core.api.queue(H1, Ok(snap(H1, 10, 100, show, rect)));
        core.api.on_snapshot.set(Some(Box::new(move || {
            assert!(!during.claim_position(), "{kind}");
            if kind == "cancelled" {
                during.cancel();
            }
        })));
        core.timed_event(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 99_980);
        assert!(core.api.on_snapshot.take().is_none());
        assert!(!pending.claim_position(), "{kind}");
    }
}

fn assert_position_refused(core: &ObservationCore<Fake>, pending: &PendingFitWriteMark) {
    use crate::window_observation::types::ObservationApi;
    use crate::window_snapshot::WindowIdentity;
    use crate::window_write::{
        test_support::Fake as Writer, WindowWriteLogEntry, WindowWriteLogger, WriteRejectReason,
    };

    struct Claim<'a>(&'a PendingFitWriteMark);
    impl WindowWriteLogger for Claim<'_> {
        fn record_window_write(&self, _: &WindowWriteLogEntry) {}

        fn before_position_attempt(&self, _: &WindowIdentity) -> bool {
            true
        }

        fn claim_auto_fit_position(&self, _: u64) -> Result<(), WriteRejectReason> {
            (self.0.position_claim())()
                .then_some(())
                .ok_or(WriteRejectReason::FirstShowInteraction)
        }
    }

    // 位置恢复后，写引擎的当前快照与初始快照一致，只有同代令牌能证明已见的冲突。
    let snapshot = core.api.snapshot(H1).unwrap();
    let writer = Writer::with_snapshots(vec![Ok(snapshot)]);
    writer.roles.borrow_mut().extend([(Some(0), Some(0)); 2]);
    let outcome =
        crate::window_write::write_auto_fit_with_api(&writer, &snapshot, R2, &Claim(pending));
    assert!(matches!(
        outcome,
        crate::window_write::WriteOutcome::Rejected {
            reason: WriteRejectReason::FirstShowInteraction
        }
    ));
    assert!(!outcome.counts_as_affected());
    assert!(writer.set_outers.borrow().is_empty());
}

#[test]
fn same_millisecond_unchanged_first_layout_does_not_revoke() {
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_CREATE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
    };
    for hidden in [false, true] {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_visible(H1, !hidden);
        let mut core = core_with(fake);
        core.seed_baseline();
        if hidden {
            core.timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 99_950);
            core.api.set_visible(H1, true);
        }
        let window = first_new(&core.timed_event(
            if hidden {
                EVENT_OBJECT_SHOW
            } else {
                EVENT_OBJECT_CREATE
            },
            H1,
            0,
            0,
            99_980,
        ));
        let pending = reserve_fit_mark(&mut core, &window);
        core.timed_event(EVENT_OBJECT_LOCATIONCHANGE, H1, 0, 0, 99_980);
        assert!(pending.claim_position(), "hidden={hidden}");
        assert!(!pending.claim_position(), "必须只领取一次");
        assert_programmatic_echo(&mut core, H1);
    }
}

#[test]
fn consumed_destroy_revokes_old_generation_without_touching_new_mark() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    let mut core = core_with(fake);
    let old = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let old_mark = reserve_fit_mark(&mut core, &old);
    core.handle_win_event(WinEventKind::Destroyed, H1);
    core.api.defaults_for(H1, 10, 101, R1);
    let new = first_new(&core.handle_win_event(WinEventKind::Created, H1));
    let new_mark = reserve_fit_mark(&mut core, &new);
    assert!(!old_mark.claim_position());
    assert!(new_mark.claim_position());
}
