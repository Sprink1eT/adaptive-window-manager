//! 新窗写入的逐次对照。第二帧留在队列中，用来捕获不应发生的纠正写入。
use super::{read_snapshot, Fake, HANDLE};
use crate::window_snapshot::{FrameSource, SnapshotError, WindowFrame, WindowSnapshot};
use crate::window_write::{
    test_support::{rect, CollectLogger, Fake as Writer},
    write_auto_fit_with_api, PlatformFailure,
};
use wm_core::frame_geometry::Rect;

fn sample(outer: Rect, dwm: Result<Rect, i32>) -> Result<WindowSnapshot, SnapshotError> {
    let edges = |r: Rect| [r.x, r.y, r.x + r.width, r.y + r.height];
    let api = Fake {
        outer: Ok(edges(outer)),
        dwm: dwm.map(edges),
        ..Fake::default()
    };
    let snapshot = read_snapshot(&api, HANDLE)?;
    let WindowFrame::Current(frame) = snapshot.frame else {
        panic!("必须为普通态")
    };
    assert_eq!(frame.outer, outer);
    assert_eq!(frame.visible, dwm.unwrap_or(outer));
    assert_eq!(
        frame.source,
        match dwm {
            Ok(_) => FrameSource::Dwm,
            Err(dwm_hresult) => FrameSource::OuterFallback { dwm_hresult },
        }
    );
    Ok(snapshot)
}

type Read = Result<WindowSnapshot, SnapshotError>;

fn initial() -> WindowSnapshot {
    sample(rect(93, 100, 1214, 807), Ok(rect(100, 100, 1200, 800))).unwrap()
}

fn target() -> Rect {
    rect(200, 150, 1000, 700)
}
fn first() -> Rect {
    rect(193, 150, 1014, 707)
}

fn run(
    before: WindowSnapshot,
    reads: &[Read],
    goal: Rect,
    requests: &[Rect],
    kind: &str,
    actual: Option<Rect>,
) {
    let writer = Writer::with_snapshots(reads.to_vec());
    writer.roles.borrow_mut().extend([(Some(0), Some(0)); 2]);
    // 只有调用失败的脚本没有写后快照。
    let failed = reads.len() == 1 && !requests.is_empty();
    if failed {
        writer
            .set_results
            .borrow_mut()
            .push_back(Err(PlatformFailure {
                api: "SetWindowPos",
                last_error: 5,
            }));
    }
    let mut undo = wm_core::undo_history::UndoHistory::new(3).unwrap();
    let other = crate::window_write::test_support::other_identity();
    let prior = undo.begin().unwrap();
    undo.record(
        &prior,
        other,
        WindowSnapshot {
            identity: other,
            ..before
        },
    )
    .unwrap();
    undo.commit(&prior, &[other]).unwrap();
    let token = undo.begin().unwrap();
    undo.record(&token, before.identity, before).unwrap();
    let logger = CollectLogger::default();
    let result = write_auto_fit_with_api(&writer, &before, goal, &logger);
    let used = reads.len() - writer.snapshots.borrow().len();
    eprintln!(
        "requests={:?} result={result:?} reads={:?}",
        writer.set_outers.borrow(),
        reads[..used]
            .iter()
            .map(|r| r.map(|s| s.frame))
            .collect::<Vec<_>>()
    );
    assert_eq!(*writer.set_outers.borrow(), requests);
    assert_eq!(*writer.targets.borrow(), vec![HANDLE; requests.len()]);
    assert_eq!(used, 1 + usize::from(!failed && !requests.is_empty()));
    assert_eq!(result.outcome_kind(), kind);
    assert_eq!(result.actual(), actual);
    assert_eq!(logger.0.borrow().len(), 1);
    assert_eq!(logger.0.borrow()[0].outcome, result);
    assert_eq!(logger.0.borrow()[0].target, goal);
    assert_eq!(logger.0.borrow()[0].actual, actual);
    assert!(!writer.calls.borrow().contains(&"restore"));
    assert_eq!(result.counts_as_affected(), !requests.is_empty());
    check_history(undo, token, before, result.counts_as_affected(), other);
}

fn check_history(
    mut undo: wm_core::undo_history::UndoHistory<
        crate::window_snapshot::WindowIdentity,
        WindowSnapshot,
    >,
    token: wm_core::undo_history::Token,
    before: WindowSnapshot,
    affected: bool,
    other: crate::window_snapshot::WindowIdentity,
) {
    if affected {
        undo.commit(&token, &[before.identity]).unwrap();
        undo.undo().unwrap();
        let (item, key, saved) = undo.next_item().unwrap();
        assert_eq!((*key, *saved), (before.identity, before));
        assert_eq!(saved.placement.show_cmd, 1);
        // 只核对待恢复项，不把未执行恢复的窗口标记成功。
        undo.confirm(&item, false).unwrap();
        assert!(undo.retry_state().is_ok());
        assert_eq!(undo.summary().history_depth, 1);
    } else {
        undo.cancel(&token).unwrap();
        undo.undo().unwrap();
        assert_eq!(*undo.next_item().unwrap().1, other);
    }
}

fn uncertain(first_read: Read, next: Read) {
    let before = initial();
    run(
        before,
        &[Ok(before), first_read, next],
        target(),
        &[first()],
        "failed_after_write",
        None,
    );
}

#[test]
fn fresh_and_negative() {
    for x in [200, -1500] {
        let goal = rect(x, 150, 1000, 700);
        let request = rect(x - 7, 150, 1014, 707);
        run(
            initial(),
            &[Ok(initial()), sample(request, Ok(goal))],
            goal,
            &[request],
            "succeeded",
            Some(goal),
        );
    }
}

fn stale() -> Read {
    sample(first(), Ok(rect(100, 100, 1200, 800)))
}

#[test]
fn stale_positive() {
    uncertain(
        stale(),
        sample(rect(293, 200, 814, 607), Ok(rect(300, 200, 800, 600))),
    );
}

#[test]
fn stale_twice() {
    uncertain(stale(), sample(rect(293, 200, 814, 607), Ok(target())));
}

#[test]
fn zero_dwm() {
    let zero = sample(first(), Ok(rect(0, 0, 0, 0)));
    assert!(matches!(
        zero,
        Err(SnapshotError::Geometry(
            wm_core::frame_geometry::GeometryError::InvalidSize
        ))
    ));
    uncertain(zero, stale());
}

#[test]
fn fallback_twice() {
    uncertain(sample(first(), Err(-1)), sample(target(), Err(-1)));
}

#[test]
fn fallback_then_dwm() {
    uncertain(
        sample(first(), Err(-1)),
        sample(target(), Ok(rect(207, 150, 986, 693))),
    );
}

#[test]
fn outer_only() {
    uncertain(sample(target(), Err(-1)), stale());
}

#[test]
fn coincident_dwm() {
    uncertain(sample(rect(293, 200, 814, 607), Ok(target())), stale());
}

#[test]
fn app_repositions() {
    let shifted = rect(466, 410, 1000, 700);
    let rewritten = sample(rect(459, 410, 1014, 707), Ok(shifted));
    run(
        initial(),
        &[Ok(initial()), rewritten, rewritten],
        target(),
        &[first()],
        "partial",
        Some(shifted),
    );
}

#[test]
fn prewrite_source_change() {
    let fallback = sample(rect(93, 100, 1214, 807), Err(-1)).unwrap();
    for (undo, engine) in [
        (initial(), fallback),
        (fallback, initial()),
        (fallback, fallback),
    ] {
        run(
            undo,
            &[Ok(engine), sample(first(), Ok(target()))],
            target(),
            &[],
            "rejected",
            None,
        );
    }
}

#[test]
fn prewrite_pair_changes() {
    run(
        initial(),
        &[stale(), sample(first(), Ok(target()))],
        target(),
        &[],
        "rejected",
        None,
    );
}

#[test]
fn set_failed_unknown() {
    run(
        initial(),
        &[Ok(initial())],
        target(),
        &[first()],
        "failed_after_write",
        None,
    );
}

#[test]
fn unchanged_after_request() {
    run(
        initial(),
        &[Ok(initial()); 3],
        target(),
        &[first()],
        "partial",
        Some(rect(100, 100, 1200, 800)),
    );
}

#[test]
fn repeated_impossible_pair() {
    let invalid = stale().unwrap();
    run(
        invalid,
        &[Ok(invalid), sample(first(), Ok(target()))],
        target(),
        &[],
        "rejected",
        None,
    );
}

#[test]
fn verified_noop() {
    let current = sample(first(), Ok(target())).unwrap();
    run(
        current,
        &[Ok(current)],
        target(),
        &[],
        "unchanged",
        Some(target()),
    );
}

#[test]
fn first_show_final_gate_runs_after_acceptance_and_before_position_call() {
    use crate::window_snapshot::WindowIdentity;
    use crate::window_write::{WindowWriteLogEntry, WindowWriteLogger, WriteRejectReason};
    use std::cell::Cell;

    struct Late(Cell<u64>);
    impl WindowWriteLogger for Late {
        fn record_window_write(&self, _: &WindowWriteLogEntry) {}
        fn before_position_attempt(&self, _: &WindowIdentity) -> bool {
            self.0.set(1251);
            true
        }
        fn before_auto_fit_position(&self, _: &WindowIdentity) -> Result<(), WriteRejectReason> {
            if wm_core::auto_fit_policy::within_first_show_deadline(1000, self.0.get()) {
                Ok(())
            } else {
                Err(WriteRejectReason::FirstShowDeadline)
            }
        }
    }

    let before = initial();
    let writer = Writer::with_snapshots(vec![Ok(before)]);
    writer.roles.borrow_mut().extend([(Some(0), Some(0)); 2]);
    let result = write_auto_fit_with_api(&writer, &before, target(), &Late(Cell::new(1249)));
    assert_eq!(result.reason_code(), "first_show_deadline");
    assert!(!result.counts_as_affected());
    assert!(writer.set_outers.borrow().is_empty());
}

#[test]
fn first_show_late_at_platform_adapter_entry_never_calls_position() {
    use crate::window_snapshot::WindowIdentity;
    use crate::window_write::{WindowWriteLogEntry, WindowWriteLogger, WriteRejectReason};
    use std::cell::Cell;

    struct Deadline<'a>(&'a Cell<u64>);
    impl WindowWriteLogger for Deadline<'_> {
        fn record_window_write(&self, _: &WindowWriteLogEntry) {}
        fn before_auto_fit_position(&self, _: &WindowIdentity) -> Result<(), WriteRejectReason> {
            // 初次最后门仍按 250ms 通过，进入平台适配器时已到 251ms。
            self.0.set(1251);
            Ok(())
        }
        fn claim_auto_fit_position(&self, now_ms: u64) -> Result<(), WriteRejectReason> {
            wm_core::auto_fit_policy::within_first_show_deadline(1000, now_ms)
                .then_some(())
                .ok_or(WriteRejectReason::FirstShowDeadline)
        }
    }

    let before = initial();
    let after = sample(first(), Ok(target())).unwrap();
    let writer = Writer::with_snapshots(vec![Ok(before), Ok(after)]);
    writer.roles.borrow_mut().extend([(Some(0), Some(0)); 3]);
    writer.auto_fit_entry_ms.set(1250);
    let outcome = write_auto_fit_with_api(
        &writer,
        &before,
        target(),
        &Deadline(&writer.auto_fit_entry_ms),
    );
    assert_eq!(outcome.reason_code(), "first_show_deadline");
    assert!(!outcome.counts_as_affected());
    assert!(writer.set_outers.borrow().is_empty());
}
