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
    while (groups.len() as u64) < n {
        let k = 20 + 2 * groups.len() as u64;
        groups.push(vec![id(k), id(k + 1)]);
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
        groups.push(vec![named("owned"), id(9)]);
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
        "lost" => Event::Lost(named(name)),
        "backspace" => Event::Backspace,
        "fullscreenBlocked" => Event::Foreground(Target::FullscreenBlocked),
        "esc" | "exception" | "hintLost" | "deliveryFailed" => Event::Cancel,
        "enter" => {
            for w in input["invalid"].as_array().into_iter().flatten() {
                checked.remove(&named(w.as_str().unwrap()));
            }
            for w in input["owned"].as_array().into_iter().flatten() {
                groups.push(vec![named(w.as_str().unwrap()), id(9)]);
            }
            if let Some(n) = input["groups"].as_u64() {
                fill(groups, n);
            }
            Event::Enter(&checked)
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
        let mut groups = vec![];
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
                .map(|_| groups.last().unwrap());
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
    let mut groups = vec![vec![id(8), id(9)]];
    s.start(0, target("private"), Setup::Ready, &groups);
    for n in [1, 2, 3, 5, 6, 7] {
        s.apply(
            1,
            n,
            Event::Foreground(Target::Ordinary(id(n))),
            &mut groups,
        );
    }
    groups.push(vec![id(2), id(10)]);
    let before = groups.clone();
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
    let result = s.apply(1, 10, Event::Enter(&checked), &mut groups);
    assert_eq!(result.changed.unwrap().count, 2);
    assert_eq!(&groups[..2], &before);
    assert_eq!(groups[2], [id(4), id(7)]);
    assert_eq!(
        s.apply(1, 11, Event::Enter(&checked), &mut groups),
        Update::default()
    );
    assert_eq!(groups.len(), 3);
}

#[test]
fn stale_inputs_cannot_expire_or_confirm_a_new_round() {
    let mut s = Selection::default();
    let mut groups = vec![];
    s.start(0, target("a"), Setup::Ready, &groups);
    s.apply(1, 1, Event::Cancel, &mut groups);
    s.start(2, target("a"), Setup::Ready, &groups);
    s.apply(2, 3, Event::Foreground(target("b")), &mut groups);
    let checked = inspect(&s);
    assert_eq!(
        s.apply(1, 4, Event::Enter(&checked), &mut groups),
        Update::default()
    );
    assert_eq!(
        s.apply(2, 30003, Event::Timer { deadline_ms: 30002 }, &mut groups),
        Update::default()
    );
    let end = s.apply(2, 30003, Event::Enter(&checked), &mut groups);
    assert_eq!(end.changed.unwrap().phase, Phase::Cancelled);
    assert!(groups.is_empty());
}

#[test]
fn repeated_backspace_and_same_instance_do_not_release_suppression() {
    let mut s = Selection::default();
    let mut groups = vec![];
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
    let mut groups = vec![];
    s.start(0, target("a"), Setup::Ready, &groups);
    s.apply(1, 1, Event::Foreground(target("b")), &mut groups);
    fill(&mut groups, 4);
    let before = groups.clone();
    let result = s.apply(1, 2, Event::Enter(&inspect(&s)), &mut groups);
    assert_eq!(result.notice, Some(Notice::Full));
    assert!(s.snapshot().unwrap().can_confirm());
    assert_eq!(groups, before);
    groups.pop();
    s.apply(1, 3, Event::Enter(&inspect(&s)), &mut groups);
    assert_eq!(&groups[..3], &before[..3]);
    assert_eq!(groups[3], [id(1), id(2)]);
}
