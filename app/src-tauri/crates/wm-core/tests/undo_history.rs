use wm_core::undo_history::{Error, UndoHistory, UndoPhaseKind, UndoSummary};

fn item(value: &serde_json::Value) -> (u64, wm_core::frame_geometry::Rect) {
    let r = &value["rect"];
    (
        value["hwnd"].as_u64().unwrap(),
        wm_core::frame_geometry::Rect {
            x: r["x"].as_i64().unwrap() as i32,
            y: r["y"].as_i64().unwrap() as i32,
            width: r["width"].as_i64().unwrap() as i32,
            height: r["height"].as_i64().unwrap() as i32,
        },
    )
}

#[test]
fn shared_cases() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/undo_history.json")).unwrap();
    verify_cases(&cases);
}

fn verify_cases(cases: &serde_json::Value) {
    let cases = cases.as_array().unwrap();
    let mut names: Vec<_> = cases.iter().map(|c| c["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["append", "capacity", "empty", "first", "lifo"]);
    for case in cases {
        let groups = case["groups"].as_array().unwrap();
        let expected = case["expected"].as_array().unwrap();
        if case["name"] == "capacity" {
            assert_eq!(groups.len(), 25);
            assert_eq!(expected.len(), 20);
            assert_eq!(case["steps"].as_u64(), Some(20));
            assert_eq!(case["remaining"].as_u64(), Some(0));
        }
        assert_eq!(expected.len() as u64, case["steps"].as_u64().unwrap());
        if case["name"] != "empty" {
            assert!(!groups.is_empty() && !expected.is_empty());
        }
        let events = case["events"].as_array().unwrap();
        for (field, count) in [("push", groups.len()), ("pop", expected.len())] {
            let mut indices: Vec<_> = events
                .iter()
                .filter_map(|e| e.get(field))
                .map(|v| v.as_u64().unwrap() as usize)
                .collect();
            indices.sort_unstable();
            assert_eq!(indices, (0..count).collect::<Vec<_>>());
        }
        let mut h = UndoHistory::default();
        for event in events {
            if let Some(index) = event.get("push") {
                let group = &groups[index.as_u64().unwrap() as usize];
                let initial = group["initial"].as_array().unwrap();
                assert!(!initial.is_empty());
                let token = h.begin().unwrap();
                let mut keys = Vec::new();
                for entry in initial.iter().chain(group["appended"].as_array().unwrap()) {
                    let (key, rect) = item(entry);
                    h.record(&token, key, rect).unwrap();
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
                h.commit(&token, &keys).unwrap();
            } else {
                let index = event["pop"].as_u64().unwrap() as usize;
                h.undo().unwrap();
                for entry in expected[index].as_array().unwrap() {
                    let (want_key, want_rect) = item(entry);
                    let (token, key, rect) = h.next_item().unwrap();
                    assert_eq!((*key, *rect), (want_key, want_rect));
                    h.confirm(&token, true).unwrap();
                }
                assert!(matches!(h.next_item(), Err(Error::Empty)));
            }
        }
        let remaining = case["remaining"].as_u64().unwrap() as usize;
        assert_eq!(h.len(), remaining);
        for _ in 0..remaining {
            h.undo().unwrap();
            loop {
                match h.next_item() {
                    Ok((token, _, _)) => h.confirm(&token, true).unwrap(),
                    Err(Error::Empty) => break,
                    Err(e) => panic!("unexpected restoration state: {e:?}"),
                }
            }
        }
        assert_eq!(h.undo(), Err(Error::Empty));
    }
}

#[test]
fn truncated_capacity_fixture_is_rejected() {
    let mut fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/undo_history.json")).unwrap();
    let case = fixture
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|case| case["name"] == "capacity")
        .unwrap();
    case["expected"].as_array_mut().unwrap().truncate(1);
    case["events"]
        .as_array_mut()
        .unwrap()
        .retain(|event| event.get("pop").is_none_or(|pop| pop.as_u64() == Some(0)));
    case["steps"] = 1.into();
    case["remaining"] = 19.into();
    assert!(std::panic::catch_unwind(|| verify_cases(&fixture)).is_err());
}

#[test]
fn cancellation_and_stale_tokens() {
    let mut h = UndoHistory::new(1).unwrap();
    let a = h.begin().unwrap();
    h.record(&a, 1, 100).unwrap();
    h.commit(&a, &[1]).unwrap();
    let b = h.begin().unwrap();
    h.record(&b, 1, 200).unwrap();
    h.cancel(&b).unwrap();
    let c = h.begin().unwrap();
    assert_eq!(h.cancel(&b), Err(Error::InvalidToken));
    assert_eq!(h.begin().unwrap_err(), Error::Busy);
    h.cancel(&c).unwrap();
    h.undo().unwrap();
    let (t, _, value) = h.next_item().unwrap();
    assert_eq!(*value, 100);
    h.confirm(&t, true).unwrap();
    let fresh = h.begin().unwrap();
    h.record(&fresh, 1, 300).unwrap();
    h.commit(&fresh, &[1]).unwrap();
    assert_eq!(h.cancel(&b), Err(Error::InvalidToken));
    h.undo().unwrap();
    let (last, _, value) = h.next_item().unwrap();
    assert_eq!(*value, 300);
    h.confirm(&last, true).unwrap();
}

#[test]
fn retry_failed_without_repeating_success() {
    let mut h = UndoHistory::default();
    let g = h.begin().unwrap();
    h.record(&g, 1, 100).unwrap();
    h.record(&g, 2, 200).unwrap();
    h.rollback(&g).unwrap();
    let (first, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 1);
    assert_eq!(h.next_item().unwrap_err(), Error::Busy);
    h.confirm(&first, true).unwrap();
    let (failed, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 2);
    h.confirm(&failed, false).unwrap();
    let round = h.retry_state().unwrap().0.clone();
    h.retry(&round).unwrap();
    let (retry, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 2);
    assert_eq!(h.confirm(&failed, true), Err(Error::InvalidToken));
    assert_eq!(h.begin().unwrap_err(), Error::Busy);
    h.confirm(&retry, true).unwrap();
    assert!(h.begin().is_ok());
}

#[test]
fn subset_and_cross_instance() {
    let mut h = UndoHistory::default();
    let mut other: UndoHistory<i32, i32> = UndoHistory::default();
    let a = h.begin().unwrap();
    let b = other.begin().unwrap();
    assert_eq!(h.record(&b, 1, 1), Err(Error::InvalidToken));
    h.record(&a, 1, 10).unwrap();
    h.record(&a, 2, 20).unwrap();
    assert_eq!(h.commit(&a, &[3]), Err(Error::InvalidItem));
    h.commit(&a, &[2]).unwrap();
    h.undo().unwrap();
    let (t, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (2, 20));
    h.confirm(&t, true).unwrap();
    assert_eq!(h.undo(), Err(Error::Empty));
    assert_eq!(
        UndoHistory::<i32, i32>::new(0).err(),
        Some(Error::InvalidCapacity)
    );
}

#[test]
fn committed_restore_failure_preserves_pending_item() {
    let mut h = UndoHistory::default();
    let t = h.begin().unwrap();
    h.record(&t, 1, 10).unwrap();
    h.record(&t, 2, 20).unwrap();
    h.commit(&t, &[1, 2]).unwrap();
    h.undo().unwrap();
    let (a, _, _) = h.next_item().unwrap();
    h.confirm(&a, true).unwrap();
    let (b, _, _) = h.next_item().unwrap();
    h.confirm(&b, false).unwrap();
    assert_eq!(h.undo(), Err(Error::Busy));
    let round = h.retry_state().unwrap().0.clone();
    h.retry(&round).unwrap();
    let (retry, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (2, 20));
    h.confirm(&retry, true).unwrap();
    assert_eq!(h.undo(), Err(Error::Empty));
}

#[test]
fn empty_commit_and_unknown_subset_preserve_history() {
    let mut h = UndoHistory::new(1).unwrap();
    let a = h.begin().unwrap();
    h.record(&a, 1, 7).unwrap();
    h.commit(&a, &[1]).unwrap();
    let b = h.begin().unwrap();
    h.record(&b, 2, 8).unwrap();
    assert_eq!(h.commit(&b, &[3]), Err(Error::InvalidItem));
    h.commit(&b, &[]).unwrap();
    assert_eq!(h.len(), 1);
    h.undo().unwrap();
    let (t, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (1, 7));
    h.confirm(&t, true).unwrap();
}

#[test]
fn first_failure_does_not_starve_next_window() {
    for rollback in [false, true] {
        let mut h = UndoHistory::default();
        let group = h.begin().unwrap();
        h.record(&group, 101, 10).unwrap();
        h.record(&group, 102, 20).unwrap();
        if rollback {
            h.rollback(&group).unwrap();
        } else {
            h.commit(&group, &[101, 102]).unwrap();
            h.undo().unwrap();
        }
        let (attempt, key, _) = h.next_item().unwrap();
        assert_eq!(*key, 101);
        h.confirm(&attempt, false).unwrap();
        let (_, key, _) = h.next_item().unwrap();
        assert_eq!(*key, 102);
    }
}

#[test]
fn first_failure_does_not_starve_and_retry_is_explicit() {
    for rollback in [false, true] {
        let mut h = UndoHistory::default();
        let t = h.begin().unwrap();
        h.record(&t, 101, 10).unwrap();
        h.record(&t, 102, 20).unwrap();
        if rollback {
            h.rollback(&t).unwrap();
        } else {
            h.commit(&t, &[101, 102]).unwrap();
            h.undo().unwrap();
        }
        let (a, key, _) = h.next_item().unwrap();
        assert_eq!(*key, 101);
        h.confirm(&a, false).unwrap();
        let (b, key, _) = h.next_item().unwrap();
        assert_eq!(*key, 102);
        h.confirm(&b, true).unwrap();
        assert_eq!(h.next_item().unwrap_err(), Error::RetryRequired);
        let (round, failed) = h.retry_state().unwrap();
        assert_eq!(failed, &[(101, 10)]);
        let round = round.clone();
        h.retry(&round).unwrap();
        assert_eq!(h.retry(&round), Err(Error::Busy));
        let (retry, key, _) = h.next_item().unwrap();
        assert_eq!(*key, 101);
        assert_eq!(h.confirm(&a, true), Err(Error::InvalidToken));
        h.confirm(&retry, true).unwrap();
        assert_eq!(h.confirm(&b, true), Err(Error::InvalidToken));
        assert_eq!(h.retry(&round), Err(Error::Empty));
        assert!(h.begin().is_ok());
    }
}

#[test]
fn all_failures_abandon_reports_and_older_history_survives() {
    for rollback in [false, true] {
        let mut h = UndoHistory::default();
        let old = h.begin().unwrap();
        h.record(&old, 1, 11).unwrap();
        h.commit(&old, &[1]).unwrap();
        let t = h.begin().unwrap();
        h.record(&t, 101, 10).unwrap();
        h.record(&t, 102, 20).unwrap();
        if rollback {
            h.rollback(&t).unwrap();
        } else {
            h.commit(&t, &[101, 102]).unwrap();
            h.undo().unwrap();
        }
        for _ in 0..2 {
            let (a, _, _) = h.next_item().unwrap();
            h.confirm(&a, false).unwrap();
        }
        let (round, failed) = h.retry_state().unwrap();
        assert_eq!(failed, &[(101, 10), (102, 20)]);
        let round = round.clone();
        h.retry(&round).unwrap();
        let (a, _, _) = h.next_item().unwrap();
        assert_eq!(h.abandon(&round).unwrap_err(), Error::Busy);
        h.confirm(&a, false).unwrap();
        let (b, _, _) = h.next_item().unwrap();
        h.confirm(&b, false).unwrap();
        let next = h.retry_state().unwrap().0.clone();
        assert_eq!(h.abandon(&round).unwrap_err(), Error::InvalidToken);
        assert_eq!(h.abandon(&next).unwrap(), vec![(101, 10), (102, 20)]);
        assert_eq!(h.abandon(&next).unwrap_err(), Error::Empty);
        h.undo().unwrap();
        let (a, key, value) = h.next_item().unwrap();
        assert_eq!((*key, *value), (1, 11));
        h.confirm(&a, true).unwrap();
        let later = h.begin().unwrap();
        h.record(&later, 7, 70).unwrap();
        h.rollback(&later).unwrap();
        let (attempt, _, _) = h.next_item().unwrap();
        h.confirm(&attempt, false).unwrap();
        assert_eq!(h.retry(&next), Err(Error::InvalidToken));
        assert_eq!(h.abandon(&next).unwrap_err(), Error::InvalidToken);
        let valid = h.retry_state().unwrap().0.clone();
        assert_eq!(h.abandon(&valid).unwrap(), vec![(7, 70)]);
    }
}

#[test]
fn full_opaque_snapshot_and_cross_instance_round() {
    #[derive(Debug, PartialEq, Eq)]
    struct Snapshot {
        rect: (i32, i32, i32, i32),
        show_cmd: u32,
        placement: (i32, i32, i32, i32),
    }
    fn fail(h: &mut UndoHistory<i32, Snapshot>) -> wm_core::undo_history::Token {
        let t = h.begin().unwrap();
        h.record(
            &t,
            1,
            Snapshot {
                rect: (10, 20, 300, 400),
                show_cmd: 3,
                placement: (-10, 12, 500, 600),
            },
        )
        .unwrap();
        h.rollback(&t).unwrap();
        let (attempt, _, s) = h.next_item().unwrap();
        assert_eq!(s.rect, (10, 20, 300, 400));
        assert_eq!(s.show_cmd, 3);
        assert_eq!(s.placement, (-10, 12, 500, 600));
        h.confirm(&attempt, false).unwrap();
        h.retry_state().unwrap().0.clone()
    }
    let mut a = UndoHistory::default();
    let mut b = UndoHistory::default();
    let ta = fail(&mut a);
    let tb = fail(&mut b);
    assert_eq!(b.retry(&ta), Err(Error::InvalidToken));
    assert_eq!(b.abandon(&ta).unwrap_err(), Error::InvalidToken);
    assert_eq!(b.abandon(&tb).unwrap()[0].1.placement, (-10, 12, 500, 600));
    assert_eq!(a.abandon(&ta).unwrap()[0].1.show_cmd, 3);
}

/// 校验 77 契约 `UndoState::validate()` 在摘要字段上的全部跨字段不变量。
/// 摘要不含 `lastFailure`（由运行时保留），故只校验计数与相位的一致性：
/// `failedCount > 0` 当且仅当 `retry_required`、`idle` 时无活跃项、
/// `canUndo` 当且仅当 `idle` 且历史非空。
fn assert_summary_invariants(s: UndoSummary) {
    let in_retry = s.phase == UndoPhaseKind::RetryRequired;
    assert_eq!(
        in_retry,
        s.failed_count > 0,
        "failed_count 与相位不一致: {s:?}"
    );
    if s.phase == UndoPhaseKind::Idle {
        assert_eq!(s.active_item_count, 0, "idle 不应有活跃项: {s:?}");
    }
    if s.phase == UndoPhaseKind::RetryRequired {
        assert_eq!(s.active_item_count, 0, "retry_required 活跃项应为 0: {s:?}");
    }
    assert_eq!(
        s.can_undo,
        s.phase == UndoPhaseKind::Idle && s.history_depth > 0,
        "can_undo 与相位/深度不一致: {s:?}"
    );
}

#[test]
fn summary_phases_idle_pending_restoring_retry_abandon() {
    let mut h = UndoHistory::default();
    // 空 Idle。
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        s,
        UndoSummary {
            can_undo: false,
            phase: UndoPhaseKind::Idle,
            history_depth: 0,
            active_item_count: 0,
            failed_count: 0,
        }
    );
    // 先提交一旧组，使恢复期间 history_depth 可观测。
    let old = h.begin().unwrap();
    h.record(&old, 1, 11).unwrap();
    h.commit(&old, &[1]).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.can_undo, s.history_depth),
        (UndoPhaseKind::Idle, true, 1)
    );
    // Pending 记录多窗：history_depth 不变，active 为已记录项数。
    let t = h.begin().unwrap();
    h.record(&t, 101, 10).unwrap();
    h.record(&t, 102, 20).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        s,
        UndoSummary {
            can_undo: false,
            phase: UndoPhaseKind::Pending,
            history_depth: 1,
            active_item_count: 2,
            failed_count: 0,
        }
    );
    // Commit 非空回 Idle，深度加一。
    h.commit(&t, &[101, 102]).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.can_undo, s.history_depth, s.active_item_count),
        (UndoPhaseKind::Idle, true, 2, 0)
    );
    // Undo 进入 Restoring（弹出最新组，深度减一）。
    h.undo().unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (
            s.phase,
            s.can_undo,
            s.history_depth,
            s.active_item_count,
            s.failed_count
        ),
        (UndoPhaseKind::Restoring, false, 1, 2, 0)
    );
    // 轮中首项失败：仍 Restoring，failed_count 恒为 0（77 硬性规定）。
    let (first, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 101);
    h.confirm(&first, false).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.active_item_count, s.failed_count),
        (UndoPhaseKind::Restoring, 1, 0)
    );
    // 末项确认后进入 RetryRequired：活跃项清零，失败计数暴露。
    let (second, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 102);
    h.confirm(&second, false).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        s,
        UndoSummary {
            can_undo: false,
            phase: UndoPhaseKind::RetryRequired,
            history_depth: 1,
            active_item_count: 0,
            failed_count: 2,
        }
    );
    // Retry 回 Restoring：active == 原 failed_count，failed 清零。
    let round = h.retry_state().unwrap().0.clone();
    h.retry(&round).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.active_item_count, s.failed_count),
        (UndoPhaseKind::Restoring, 2, 0)
    );
    // 再全失败进 RetryRequired，Abandon 回 Idle（旧组仍可撤销）。
    for _ in 0..2 {
        let (attempt, _, _) = h.next_item().unwrap();
        h.confirm(&attempt, false).unwrap();
    }
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(s.phase, UndoPhaseKind::RetryRequired);
    assert_eq!(s.failed_count, 2);
    let round = h.retry_state().unwrap().0.clone();
    assert_eq!(h.abandon(&round).unwrap(), vec![(101, 10), (102, 20)]);
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (
            s.phase,
            s.can_undo,
            s.history_depth,
            s.active_item_count,
            s.failed_count
        ),
        (UndoPhaseKind::Idle, true, 1, 0, 0)
    );
    // 成功撤销旧组后回空 Idle。
    h.undo().unwrap();
    let (attempt, _, _) = h.next_item().unwrap();
    h.confirm(&attempt, true).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.can_undo, s.history_depth),
        (UndoPhaseKind::Idle, false, 0)
    );
}

#[test]
fn summary_pending_cancel_and_rollback_paths() {
    let mut h = UndoHistory::default();
    // Pending 后 Cancel 回 Idle，无历史。
    let t = h.begin().unwrap();
    h.record(&t, 1, 10).unwrap();
    h.record(&t, 2, 20).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!((s.phase, s.active_item_count), (UndoPhaseKind::Pending, 2));
    h.cancel(&t).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.can_undo, s.history_depth, s.active_item_count),
        (UndoPhaseKind::Idle, false, 0, 0)
    );
    // Pending 后 Rollback 进 Restoring，逐项成功后回 Idle。
    let t = h.begin().unwrap();
    h.record(&t, 1, 10).unwrap();
    h.record(&t, 2, 20).unwrap();
    h.rollback(&t).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (
            s.phase,
            s.history_depth,
            s.active_item_count,
            s.failed_count
        ),
        (UndoPhaseKind::Restoring, 0, 2, 0)
    );
    let (a, _, _) = h.next_item().unwrap();
    h.confirm(&a, false).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    // 首项失败仍 Restoring 且 failed_count == 0。
    assert_eq!((s.phase, s.failed_count), (UndoPhaseKind::Restoring, 0));
    let (b, _, _) = h.next_item().unwrap();
    h.confirm(&b, true).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!((s.phase, s.failed_count), (UndoPhaseKind::RetryRequired, 1));
    assert_eq!(s.active_item_count, 0);
    let round = h.retry_state().unwrap().0.clone();
    h.retry(&round).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(
        (s.phase, s.active_item_count, s.failed_count),
        (UndoPhaseKind::Restoring, 1, 0)
    );
    let (c, _, _) = h.next_item().unwrap();
    h.confirm(&c, true).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(s.phase, UndoPhaseKind::Idle);
    // 空 Pending 直接 Rollback 回 Idle（无项可恢复）。
    let t = h.begin().unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!((s.phase, s.active_item_count), (UndoPhaseKind::Pending, 0));
    h.rollback(&t).unwrap();
    let s = h.summary();
    assert_summary_invariants(s);
    assert_eq!(s.phase, UndoPhaseKind::Idle);
}
