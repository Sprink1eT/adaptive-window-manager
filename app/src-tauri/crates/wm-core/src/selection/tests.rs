use super::*;
use crate::auto_fit_policy::WindowId;
use serde_json::{json, Value};

fn id(n: u64) -> WindowInstance {
    WindowInstance {
        window_id: WindowId::new(n).unwrap(),
        generation: 1,
    }
}

fn named(name: &str) -> WindowInstance {
    id(match name {
        "a" => 1,
        "b" => 2,
        "c" => 3,
        "private" => 4,
        "owned" => 5,
        "fullscreenOK" => 6,
        "maximized" => 7,
        _ => panic!("unknown id {name}"),
    })
}

fn target(name: &str) -> Target {
    match name {
        "unknown" => Target::Unknown,
        "elevated" => Target::Elevated,
        "desktop" => Target::Desktop,
        "taskbar" | "startMenu" | "switcher" | "notifications" | "self" => Target::Excluded,
        "fullscreenBlocked" => Target::FullscreenBlocked,
        "private" => Target::Protected(named(name)),
        "full" | "hintFailed" | "partialKeys" => Target::Ordinary(id(1)),
        _ => Target::Ordinary(named(name)),
    }
}

fn fill(groups: &mut Groups, n: u64) {
    while (groups.active().len() as u64) < n {
        let k = 20 + 2 * groups.active().len() as u64;
        groups.confirm(vec![id(k), id(k + 1)], None).unwrap();
    }
}

fn inspect(selected: &Selection) -> HashMap<WindowInstance, Target> {
    selected
        .members()
        .iter()
        .map(|&w| {
            (
                w,
                if w == id(4) {
                    Target::Protected(w)
                } else {
                    Target::Ordinary(w)
                },
            )
        })
        .collect()
}

fn step(s: &mut Selection, groups: &mut Groups, data: &Value) -> Update {
    let at = data["at"].as_u64().unwrap();
    let input = &data["input"];
    let name = input.as_str().or(input["id"].as_str()).unwrap_or("");
    if name == "owned" {
        groups.confirm(vec![named("owned"), id(9)], None).unwrap();
    }
    let mut checked = inspect(s);
    let event = match data["op"].as_str().unwrap() {
        "start" => {
            if name == "full" {
                fill(groups, 4);
            }
            let setup = match name {
                "partialKeys" => Setup::PartialKeys,
                "hintFailed" => Setup::HintFailed,
                _ => Setup::Ready,
            };
            return s.start(at, target(name), setup, groups);
        }
        "foreground" => Event::Foreground(target(name)),
        "timer" => Event::Timer {
            deadline_ms: input.as_u64().unwrap(),
        },
        "lost" => {
            return s
                .invalidate(at, &groups.session(), named(name), groups)
                .unwrap()
                .0
        }
        "backspace" => Event::Backspace,
        "fullscreenBlocked" => Event::Foreground(Target::FullscreenBlocked),
        "esc" | "exception" | "hintLost" | "deliveryFailed" => Event::Cancel,
        "enter" => {
            for w in input["invalid"].as_array().into_iter().flatten() {
                checked.remove(&named(w.as_str().unwrap()));
            }
            for w in input["owned"].as_array().into_iter().flatten() {
                groups
                    .confirm(vec![named(w.as_str().unwrap()), id(9)], None)
                    .unwrap();
            }
            if let Some(n) = input["groups"].as_u64() {
                fill(groups, n);
            }
            Event::Enter(&checked, None)
        }
        op => panic!("unknown op {op}"),
    };
    s.apply(1, at, event, groups)
}

#[test]
fn shared_selection_scenarios() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../ui/src/ipc/fixtures/m2-group-list-v1.json"
    ))
    .unwrap();
    let cases = fixture["selection_scenarios"].as_array().unwrap();
    assert_eq!(cases.len(), 21);
    let mut steps = 0;
    for case in cases {
        let mut s = Selection::default();
        let mut groups = Groups::new();
        let mut last = None;
        for data in case["steps"].as_array().unwrap() {
            steps += 1;
            let update = step(&mut s, &mut groups, data);
            if let Some(current) = update.changed {
                assert_eq!(
                    current.version,
                    last.map_or(1, |prev: Snapshot| prev.version + 1)
                );
                assert_eq!(
                    current.can_confirm(),
                    current.phase == Phase::Collecting && current.count >= 2
                );
                last = Some(current);
            }
            let active = s.snapshot().is_some();
            assert_eq!(s.snapshot(), last.filter(|r| r.phase == Phase::Collecting));
            let expected = &data["expect"];
            let created = update
                .changed
                .filter(|r| r.phase == Phase::Confirmed)
                .map(|_| &groups.active().last().unwrap().members);
            let expected_group = expected["created"].as_array().map(|a| {
                a.iter()
                    .map(|w| named(w.as_str().unwrap()))
                    .collect::<Vec<_>>()
            });
            assert_eq!(created, expected_group.as_ref());
            let notice = update.notice.map(|n| {
                let mut name = format!("{n:?}");
                name[..1].make_ascii_lowercase();
                name
            });
            // keys/hint 只核对接线层应维持的状态，无真实注册或提示资源。
            let actual = json!({
                "phase": last.map_or("idle".to_owned(), |r| format!("{:?}",r.phase).to_lowercase()),
                "count": last.map_or(0, |r| r.count),
                "deadline": s.deadline_ms(), "notice": notice,
                "keys": if active {3} else {0}, "hint": active
            });
            for (key, value) in actual.as_object().unwrap() {
                assert_eq!(value, &expected[key], "{} {data} {key}", case["name"]);
            }
        }
    }
    assert_eq!(steps, 65);
}

#[test]
fn recheck_rejects_reused_instance_unknown_permission_and_other_group() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    groups.confirm(vec![id(8), id(9)], None).unwrap();
    s.start(0, target("private"), Setup::Ready, &groups);
    for n in [1, 2, 3, 5, 6, 7] {
        s.apply(
            1,
            n,
            Event::Foreground(Target::Ordinary(id(n))),
            &mut groups,
        );
    }
    groups.confirm(vec![id(2), id(10)], None).unwrap();
    let before = groups.active().to_vec();
    let mut checked = inspect(&s);
    checked.insert(
        id(1),
        Target::Ordinary(WindowInstance {
            generation: 2,
            ..id(1)
        }),
    );
    checked.insert(id(3), Target::Elevated);
    checked.insert(id(5), Target::Unknown);
    checked.remove(&id(6));
    let result = s.apply(1, 10, Event::Enter(&checked, None), &mut groups);
    assert_eq!(result.changed.unwrap().count, 2);
    assert_eq!(&groups.active()[..2], &before);
    assert_eq!(groups.active()[2].members, [id(4), id(7)]);
    assert_eq!(
        s.apply(1, 11, Event::Enter(&checked, None), &mut groups),
        Update::default()
    );
    assert_eq!(groups.active().len(), 3);
}

#[test]
fn stale_inputs_cannot_expire_or_confirm_a_new_round() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    s.start(0, target("a"), Setup::Ready, &groups);
    s.apply(1, 1, Event::Cancel, &mut groups);
    s.start(2, target("a"), Setup::Ready, &groups);
    s.apply(2, 3, Event::Foreground(target("b")), &mut groups);
    let checked = inspect(&s);
    assert_eq!(
        s.apply(1, 4, Event::Enter(&checked, None), &mut groups),
        Update::default()
    );
    assert_eq!(
        s.apply(2, 30003, Event::Timer { deadline_ms: 30002 }, &mut groups),
        Update::default()
    );
    let end = s.apply(2, 30003, Event::Enter(&checked, None), &mut groups);
    assert_eq!(end.changed.unwrap().phase, Phase::Cancelled);
    assert!(groups.active().is_empty());
}

#[test]
fn repeated_backspace_and_same_instance_do_not_release_suppression() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    s.start(0, target("a"), Setup::Ready, &groups);
    for (at, event) in [
        (1, Event::Foreground(target("b"))),
        (2, Event::Foreground(target("c"))),
        (3, Event::Backspace),
        (4, Event::Backspace),
        (5, Event::Foreground(target("c"))),
    ] {
        s.apply(1, at, event, &mut groups);
    }
    assert_eq!(s.members(), &[id(1)]);
    assert_eq!(s.deadline_ms(), Some(30004));
    let new = WindowInstance {
        generation: 2,
        ..id(3)
    };
    s.apply(1, 6, Event::Foreground(Target::Protected(new)), &mut groups);
    assert_eq!(s.members(), &[id(1), new]);
}

#[test]
fn capacity_failure_keeps_existing_groups_and_retry_uses_fresh_ownership() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    s.start(0, target("a"), Setup::Ready, &groups);
    s.apply(1, 1, Event::Foreground(target("b")), &mut groups);
    fill(&mut groups, 4);
    let before = groups.active().to_vec();
    let result = s.apply(1, 2, Event::Enter(&inspect(&s), None), &mut groups);
    assert_eq!(result.notice, Some(Notice::Full));
    assert!(s.snapshot().unwrap().can_confirm());
    assert_eq!(groups.active(), before);
    groups.dissolve(&before[3].revision).unwrap();
    s.apply(1, 3, Event::Enter(&inspect(&s), None), &mut groups);
    assert_eq!(&groups.active()[..3], &before[..3]);
    assert_eq!(groups.active()[3].members, [id(1), id(2)]);
}

fn create(
    s: &mut Selection,
    groups: &mut Groups,
    members: &[u64],
    foreground: Option<WindowInstance>,
) -> GroupRevision {
    let round = s
        .start(0, Target::Ordinary(id(members[0])), Setup::Ready, groups)
        .changed
        .unwrap()
        .round;
    for &n in &members[1..] {
        s.apply(round, 1, Event::Foreground(Target::Ordinary(id(n))), groups);
    }
    let end = s.apply(round, 2, Event::Enter(&inspect(s), foreground), groups);
    assert_eq!(end.changed.unwrap().phase, Phase::Confirmed);
    groups.active().last().unwrap().revision.clone()
}

#[test]
fn removal_checks_only_the_requested_revision_and_dissolves_only_that_group() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    let a = create(&mut s, &mut groups, &[1, 2, 3], Some(id(2)));
    let b = create(&mut s, &mut groups, &[4, 5], Some(id(2)));
    let second = groups.active()[1].clone();
    assert_ne!(a.id, b.id);
    assert_eq!(groups.list_version(), 2);
    assert_eq!(
        groups.remove(&a, id(4), |_| panic!()),
        Err(GroupError::MemberNotFound)
    );
    assert_eq!(
        groups.remove(&a, id(2), Recheck::Verified),
        Ok(Change::Removed)
    );
    let updated = groups.active()[0].revision.clone();
    assert_eq!(updated.id, a.id);
    assert_eq!(updated.version, 2);
    assert_eq!(groups.active()[0].members, [id(1), id(3)]);
    assert_eq!(groups.active()[0].current, None);
    assert_eq!(
        groups.remove(&a, id(1), |_| panic!()),
        Err(GroupError::StaleState)
    );
    assert_eq!(groups.dissolve(&a), Err(GroupError::StaleState));
    assert_eq!(groups.list_version(), 3);
    assert_eq!(
        groups.remove(&updated, id(1), Recheck::Verified),
        Ok(Change::Dissolved(GroupRevision {
            id: a.id.clone(),
            version: 3
        }))
    );
    assert_eq!(groups.active(), &[second]);
    assert_eq!(groups.dissolve(&updated), Err(GroupError::StaleState));
    assert_eq!(groups.list_version(), 4);

    // 重建同样成员也不能复用旧身份，原来在第二位的组仍按自身标识解散。
    let c = create(&mut s, &mut groups, &[1, 2, 3], None);
    assert_ne!(a.id, c.id);
    assert_eq!(
        groups.remove(&a, id(1), |_| panic!()),
        Err(GroupError::StaleState)
    );
    assert!(matches!(groups.dissolve(&b), Ok(Change::Dissolved(_))));
    assert_eq!(groups.active()[0].revision, c);
    let mut other = Groups::new();
    create(&mut Selection::default(), &mut other, &[1, 2, 3], None);
    assert_eq!(other.dissolve(&c), Err(GroupError::StaleState));
}

#[test]
fn foreground_is_one_readback_per_commit_and_never_inferred_from_selection_order() {
    let mut s = Selection::default();
    let mut groups = Groups::new();
    create(&mut s, &mut groups, &[1, 2], Some(id(1)));
    assert_eq!(groups.active()[0].current, Some(id(1)));
    create(&mut s, &mut groups, &[3, 4], Some(id(3)));
    let verify = |groups: &Groups, version, a, b| {
        assert_eq!(groups.list_version(), version);
        let [first, second] = groups.active() else {
            panic!()
        };
        assert_eq!((first.revision.version, first.current), a);
        assert_eq!((second.revision.version, second.current), b);
    };
    verify(&groups, 2, (2, None), (1, Some(id(3))));
    groups.observe_foreground(Some(id(2))).unwrap();
    groups.observe_foreground(Some(id(2))).unwrap();
    verify(&groups, 3, (3, Some(id(2))), (2, None));
    groups.observe_foreground(Some(id(99))).unwrap();
    groups.observe_foreground(None).unwrap();
    verify(&groups, 4, (4, None), (2, None));
}

#[test]
fn invalidation_during_selection_does_not_reset_count_deadline_or_other_groups() {
    let mut groups = Groups::new();
    let mut s = Selection::default();
    let a = create(&mut s, &mut groups, &[1, 2, 3], Some(id(1)));
    let b = create(&mut s, &mut groups, &[4, 5], Some(id(1)));
    let first = s.start(10, target("a"), Setup::Ready, &groups);
    assert_eq!(first.notice, Some(Notice::Owned));
    let snapshot = s
        .start(20, target("maximized"), Setup::Ready, &groups)
        .changed
        .unwrap();
    let deadline = s.deadline_ms();
    let owned = s.apply(
        snapshot.round,
        25,
        Event::Foreground(target("a")),
        &mut groups,
    );
    assert_eq!(owned.notice, Some(Notice::Owned));
    let reused = WindowInstance {
        generation: 2,
        ..id(1)
    };
    assert_eq!(groups.invalidate(&groups.session(), reused), Ok(None));
    assert_eq!(groups.list_version(), 2);
    assert_eq!(
        s.invalidate(30, &groups.session(), id(1), &mut groups)
            .unwrap()
            .1,
        Some(Change::Removed)
    );
    assert_eq!(groups.active()[0].members, [id(2), id(3)]);
    assert_eq!(groups.active()[0].current, None);
    assert_eq!(groups.dissolve(&a), Err(GroupError::StaleState));
    assert!(matches!(
        s.invalidate(40, &groups.session(), id(3), &mut groups)
            .unwrap()
            .1,
        Some(Change::Dissolved(_))
    ));
    assert_eq!(groups.active()[0].revision, b);
    assert_eq!(groups.list_version(), 4);
    assert_eq!(s.snapshot(), Some(snapshot));
    assert_eq!(s.deadline_ms(), deadline);
    s.apply(
        snapshot.round,
        50,
        Event::Foreground(target("b")),
        &mut groups,
    );
    s.apply(
        snapshot.round,
        60,
        Event::Enter(&inspect(&s), None),
        &mut groups,
    );
    assert_eq!(groups.active()[1].members, [id(7), id(2)]);
    assert_eq!(groups.active()[0].revision, b);
}

#[test]
fn uncertain_recheck_keeps_pair_but_confirmed_loss_returns_stale_and_tombstone() {
    let mut groups = Groups::new();
    let a = create(&mut Selection::default(), &mut groups, &[1, 2], Some(id(2)));
    let reused = WindowInstance {
        generation: 2,
        ..id(1)
    };
    for result in [Recheck::Uncertain, Recheck::Verified(reused)] {
        assert_eq!(
            groups.remove(&a, id(1), |_| result),
            Err(GroupError::StaleState)
        );
    }
    assert_eq!(groups.list_version(), 1);
    assert_eq!(groups.active()[0].current, Some(id(2)));
    assert_eq!(
        groups.remove(&a, id(1), |_| Recheck::Lost),
        Err(GroupError::StaleAfterInvalidation(Change::Dissolved(
            GroupRevision {
                id: a.id.clone(),
                version: 2
            }
        )))
    );
    assert!(groups.active().is_empty());
    assert_eq!(groups.invalidate(&groups.session(), id(1)), Ok(None));
    assert_eq!(groups.list_version(), 2);
}

#[test]
fn four_groups_limit_is_released_only_by_dissolution() {
    let mut groups = Groups::new();
    let mut s = Selection::default();
    let first = create(&mut s, &mut groups, &[1, 2, 3], None);
    for n in [4, 6, 8] {
        create(&mut s, &mut groups, &[n, n + 1], None);
    }
    groups.remove(&first, id(3), Recheck::Verified).unwrap();
    assert_eq!(
        s.start(0, target("c"), Setup::Ready, &groups).notice,
        Some(Notice::Full)
    );
    assert!(matches!(
        groups.invalidate(&groups.session(), id(2)),
        Ok(Some(Change::Dissolved(_)))
    ));
    create(&mut s, &mut groups, &[1, 3], None);
    assert_eq!(groups.active().len(), 4);
    assert_eq!(groups.list_version(), 7);
}

#[test]
fn confirmed_loss_at_selection_deadline_still_retires_existing_group() {
    let mut groups = Groups::new();
    let mut s = Selection::default();
    let key = groups.session();
    let a = create(&mut s, &mut groups, &[1, 2], None);
    s.start(20, target("c"), Setup::Ready, &groups);
    let (end, change) = s.invalidate(30020, &key, id(1), &mut groups).unwrap();
    assert_eq!(
        change,
        Some(Change::Dissolved(GroupRevision {
            id: a.id,
            version: 2
        }))
    );
    assert_eq!(end.changed.unwrap().phase, Phase::Cancelled);
    assert!(groups.active().is_empty());
}
