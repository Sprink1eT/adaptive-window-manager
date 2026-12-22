use super::*;
use std::collections::HashMap;
use wm_core::{auto_fit_policy::WindowId, selection::Notice};

fn id(n: u64) -> WindowInstance {
    WindowInstance {
        window_id: WindowId::new(n).unwrap(),
        generation: 1,
    }
}

fn window(n: u64) -> Target {
    Target::Ordinary(id(n))
}

#[derive(Default)]
struct Keys {
    active: HashMap<u32, i32>,
    attempts: usize,
    conflict: Option<VIRTUAL_KEY>,
    stuck: Vec<i32>,
    retired_ids: Option<Vec<i32>>,
    fail_retirement: bool,
}

impl HotkeyBackend for &mut Keys {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        assert_eq!(modifiers, MOD_NOREPEAT.0);
        assert!(self.retired_ids.is_none());
        self.attempts += 1;
        if self.conflict.is_some_and(|key| u32::from(key.0) == vk) {
            return Err(1409);
        }
        assert!(self.active.insert(vk, id).is_none());
        Ok(())
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        assert!(self.retired_ids.is_none());
        if self.stuck.contains(&id) {
            return Err(5);
        }
        assert!(self.active.values().any(|&key| key == id));
        self.active.retain(|_, key| *key != id);
        Ok(())
    }
}

impl SelectionBackend for &mut Keys {
    fn retire_receiver(&mut self, failed_ids: Vec<i32>) -> bool {
        assert_eq!(self.active.len(), failed_ids.len());
        assert!(failed_ids
            .iter()
            .all(|id| self.active.values().any(|v| v == id)));
        assert!(self.retired_ids.replace(failed_ids).is_none());
        if self.fail_retirement {
            return false;
        }
        self.active.clear();
        true
    }
}

#[derive(Default)]
struct Host {
    now: u64,
    cost: u64,
    checked: Vec<WindowInstance>,
    targets: HashMap<WindowInstance, Target>,
    hint: Option<usize>,
    shows: usize,
    fail_hint: bool,
    timer: Option<(u64, u64)>,
    arms: usize,
    fail_timer: bool,
    interrupted: bool,
}

impl SelectionHost for &mut Host {
    fn now_ms(&self) -> u64 {
        self.now
    }

    fn recheck(&mut self, member: WindowInstance) -> Target {
        self.checked.push(member);
        self.now += self.cost;
        self.targets
            .get(&member)
            .copied()
            .unwrap_or(Target::Unknown)
    }

    fn show_count_and_escape_no_activate(&mut self, count: usize) -> bool {
        // 故意先分配再失败，验证失败也释放。
        self.shows += 1;
        self.hint = Some(count);
        !self.fail_hint
    }

    fn release_hint(&mut self) {
        self.hint = None;
    }

    fn arm_timer(&mut self, round: u64, deadline_ms: u64) -> bool {
        self.arms += 1;
        self.timer = Some((round, deadline_ms));
        !self.fail_timer
    }

    fn can_commit(&self) -> bool {
        !self.interrupted
    }

    fn stop_timer(&mut self) {
        self.timer = None;
    }
}

#[derive(Default)]
struct Rig {
    keys: Keys,
    host: Host,
}

type Session<'a> = SelectionSession<&'a mut Keys, &'a mut Host>;

impl Rig {
    fn session(&mut self) -> Session<'_> {
        SelectionSession::new(&mut self.keys, &mut self.host)
    }
}

fn press(s: &Session, vk: VIRTUAL_KEY) -> Input {
    Input::Hotkey(s.backend.active[&u32::from(vk.0)])
}

fn pair(groups: &mut Groups, a: u64, b: u64) {
    let mut selection = Selection::default();
    selection.start(0, window(a), Setup::Ready, groups);
    selection.apply(1, 1, Event::Foreground(window(b)), groups);
    let checked = [(id(a), window(a)), (id(b), window(b))].into();
    let update = selection.apply(1, 2, Event::Enter(&checked, None), groups);
    assert_eq!(update.changed.unwrap().phase, Phase::Confirmed);
}
fn assert_clean(s: &Session) {
    assert_eq!(s.snapshot(), None);
    assert!(s.backend.active.is_empty());
    assert_eq!(s.host.timer, None);
    assert_eq!(s.host.hint, None);
}

fn start(s: &mut Session, groups: &mut Groups) -> u64 {
    let first = s.start(window(1), groups).update.changed.unwrap();
    assert_eq!(first.phase, Phase::Collecting);
    assert_eq!((first.count, first.version), (1, 1));
    assert_eq!(s.host.hint, Some(1));
    assert_eq!(s.host.timer, Some((first.round, s.host.now + 30_000)));
    assert_eq!(s.backend.active.len(), 3);
    first.round
}

#[test]
fn rejected_first_and_capacity_never_attempt_setup() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    pair(&mut groups, 2, 3);
    for (first, reason) in [
        (Target::Unknown, Notice::Unknown),
        (Target::Elevated, Notice::Elevated),
        (Target::Desktop, Notice::Desktop),
        (Target::Excluded, Notice::Excluded),
        (Target::FullscreenBlocked, Notice::FullscreenBlocked),
        (Target::Protected(id(2)), Notice::Owned),
    ] {
        assert_eq!(s.start(first, &mut groups).update.notice, Some(reason));
        assert_clean(&s);
    }
    for n in 4..7 {
        pair(&mut groups, n, n + 10);
    }
    assert_eq!(
        s.start(window(1), &mut groups).update.notice,
        Some(Notice::Full)
    );
    assert_eq!((s.backend.attempts, s.host.shows, s.host.arms), (0, 0, 0));
    assert_clean(&s);
}

#[test]
fn partial_setup_never_opens_a_round_and_releases_every_acquired_resource() {
    for conflict in [None, Some(VK_BACK), Some(VK_RETURN), Some(VK_ESCAPE)] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        s.backend.conflict = conflict;
        s.host.fail_hint = conflict.is_none();
        let result = s.start(window(1), &mut Groups::new());
        let reason = if conflict.is_none() {
            Notice::HintFailed
        } else {
            Notice::PartialKeys
        };
        assert_eq!(result.update.notice, Some(reason));
        assert_eq!(result.update.changed, None);
        assert_eq!(s.host.shows, 1);
        assert_eq!(s.host.arms, 0);
        assert_clean(&s);
        s.backend.conflict = None;
        s.host.fail_hint = false;
        assert_eq!(start(&mut s, &mut Groups::new()), 1);
    }
}

#[test]
fn backspace_renews_once_and_suppresses_the_same_foreground_until_it_leaves() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    pair(&mut groups, 3, 4);
    let r = start(&mut s, &mut groups);
    s.host.now = 5;
    assert_eq!(s.start(window(2), &mut groups), Outcome::default());
    assert_eq!((s.backend.attempts, s.host.shows, s.host.arms), (3, 1, 1));
    let fg = Input::Foreground(window(2));
    let _ = s.handle(r, fg, &mut groups);
    assert_eq!(s.host.hint, Some(2));
    s.host.now = 10;
    let _ = s.handle(r, press(&s, VK_BACK), &mut groups);
    assert_eq!(s.host.hint, Some(1));
    s.host.now = 20;
    assert_eq!(s.handle(r, fg, &mut groups), Outcome::default());
    let owned = s.handle(r, Input::Foreground(window(3)), &mut groups);
    assert_eq!(owned.update.notice, Some(Notice::Owned));
    assert_eq!(s.host.timer, Some((r, 30_010)));
    let _ = s.handle(r, fg, &mut groups);
    assert_eq!(s.host.timer, Some((r, 30_020)));
    assert_eq!(s.host.hint, Some(2));
    let _ = s.invalidate(&groups.session(), id(2), &mut groups).unwrap();
    assert_eq!(s.host.hint, Some(1));
    let _ = s.handle(r, press(&s, VK_BACK), &mut groups);
    assert_clean(&s);
}

#[test]
fn enter_rechecks_instances_ownership_and_capacity_under_the_same_borrow() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    let r = start(&mut s, &mut groups);
    for n in 2..=5 {
        let _ = s.handle(r, Input::Foreground(window(n)), &mut groups);
    }
    let enter = press(&s, VK_RETURN);
    pair(&mut groups, 3, 8);
    s.host.targets.extend([
        (id(1), Target::Protected(id(1))),
        (
            id(2),
            Target::Ordinary(WindowInstance {
                generation: 2,
                ..id(2)
            }),
        ),
        (id(3), window(3)),
        (id(4), Target::Elevated),
    ]);
    let one = s.handle(r, enter, &mut groups).update.changed.unwrap();
    assert_eq!(s.host.checked, (1..=5).map(id).collect::<Vec<_>>());
    assert!(!one.can_confirm());
    assert_eq!(s.host.hint, Some(1));
    let _ = s.handle(r, Input::Foreground(window(6)), &mut groups);
    s.host.targets.insert(id(6), window(6));
    for n in 10..13 {
        pair(&mut groups, n, n + 10);
    }
    let before = groups.active().to_vec();
    s.host.now = 10;
    assert_eq!(
        s.handle(r, enter, &mut groups).update.notice,
        Some(Notice::Full)
    );
    assert_eq!(groups.active(), before);
    assert_eq!(s.host.timer, Some((r, 30_000)));
    assert_eq!(s.host.hint, Some(2));
    groups.dissolve(&before[3].revision).unwrap();
    let end = s.handle(r, enter, &mut groups).update.changed.unwrap();
    assert_eq!(end.phase, Phase::Confirmed);
    assert_eq!(&groups.active()[..3], &before[..3]);
    assert_eq!(groups.active()[3].members, [id(1), id(6)]);
    assert_clean(&s);
    assert_eq!(s.handle(r, enter, &mut groups), Outcome::default());
}

#[test]
fn old_keys_rounds_and_obsolete_timers_cannot_expire_or_confirm_current_round() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    let old = start(&mut s, &mut groups);
    let stale = press(&s, VK_RETURN);
    let _ = s.handle(old, press(&s, VK_ESCAPE), &mut groups);
    assert_clean(&s);
    let r = start(&mut s, &mut groups);
    s.host.now = 10;
    let _ = s.handle(r, Input::Foreground(window(2)), &mut groups);
    let timer = Input::Timer {
        deadline_ms: 30_010,
    };
    let _ = s.handle(r, timer, &mut groups);
    assert_eq!(s.host.arms, 4); // 早到的单次回调按同一截止重挂。
    s.host.now = 30_010;
    for (round, input) in [
        (old, Input::Cancel),
        (old, Input::Foreground(window(3))),
        (old, timer),
        (old, press(&s, VK_RETURN)),
        (r, stale),
        (
            r,
            Input::Timer {
                deadline_ms: 30_000,
            },
        ),
    ] {
        assert_eq!(s.handle(round, input, &mut groups), Outcome::default());
    }
    assert_eq!(s.host.timer, Some((r, 30_010)));
    assert_eq!(s.host.hint, Some(2));
    assert!(s.host.checked.is_empty());
    let end = s.handle(r, timer, &mut groups).update.changed.unwrap();
    assert_eq!((end.phase, end.count), (Phase::Cancelled, 0));
    assert_clean(&s);
}

#[test]
fn enter_times_out_before_or_during_recheck() {
    for now in [30_000, 29_998] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        let mut groups = Groups::new();
        let r = start(&mut s, &mut groups);
        let _ = s.handle(r, Input::Foreground(window(2)), &mut groups);
        s.host.now = now;
        s.host.cost = 1;
        s.host
            .targets
            .extend([(id(1), window(1)), (id(2), window(2))]);
        let out = s.handle(r, press(&s, VK_RETURN), &mut groups);
        assert_eq!(out.update.changed.unwrap().phase, Phase::Cancelled);
        assert_eq!(s.host.checked.len(), if now == 30_000 { 0 } else { 2 });
        assert!(groups.active().is_empty());
        assert_clean(&s);
    }
}

#[test]
fn loss_of_hint_timer_or_all_members_cancels_before_delivery() {
    for case in ["hint", "timer", "lost", "fullscreen", "exception", "enter"] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        let mut groups = Groups::new();
        pair(&mut groups, 3, 4);
        let r = start(&mut s, &mut groups);
        s.host.now = 1;
        s.host.fail_hint = case == "hint";
        s.host.fail_timer = case == "timer";
        let outcome = if case == "lost" {
            s.invalidate(&groups.session(), id(1), &mut groups)
                .unwrap()
                .0
        } else {
            let input = match case {
                "hint" | "timer" => Input::Foreground(window(2)),
                "fullscreen" => Input::Foreground(Target::FullscreenBlocked),
                "exception" => Input::Cancel,
                "enter" => press(&s, VK_RETURN),
                _ => unreachable!(),
            };
            s.handle(r, input, &mut groups)
        };
        let end = outcome.update.changed.unwrap();
        assert_eq!((end.phase, end.count), (Phase::Cancelled, 0));
        assert_eq!(groups.active().len(), 1);
        assert_eq!(groups.active()[0].members, [id(3), id(4)]);
        assert_clean(&s);
    }
}

#[test]
fn unregister_failure_retires_the_receiver_before_returning() {
    for case in ["cancel", "partial", "confirm", "first_timer", "shutdown"] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        let mut groups = Groups::new();
        s.backend.stuck = vec![MIN_HOTKEY_ID];
        let out = match case {
            "partial" => {
                s.backend.conflict = Some(VK_ESCAPE);
                s.start(window(1), &mut groups)
            }
            "first_timer" => {
                s.host.fail_timer = true;
                s.start(window(1), &mut groups)
            }
            "shutdown" => {
                start(&mut s, &mut groups);
                s.shutdown(&mut groups)
            }
            "cancel" => {
                let r = start(&mut s, &mut groups);
                s.handle(r, Input::Cancel, &mut groups)
            }
            "confirm" => {
                let r = start(&mut s, &mut groups);
                let _ = s.handle(r, Input::Foreground(window(2)), &mut groups);
                s.host
                    .targets
                    .extend([(id(1), window(1)), (id(2), window(2))]);
                s.handle(r, press(&s, VK_RETURN), &mut groups)
            }
            _ => unreachable!(),
        };
        match case {
            "partial" => {
                assert_eq!(out.update.notice, Some(Notice::PartialKeys));
                assert_eq!(out.update.changed, None);
            }
            "confirm" => {
                assert_eq!(out.update.changed.unwrap().phase, Phase::Confirmed);
                assert_eq!(groups.active().len(), 1);
                assert_eq!(groups.active()[0].members, [id(1), id(2)]);
            }
            _ => assert_eq!(out.update.changed.unwrap().phase, Phase::Cancelled),
        }
        assert_eq!(s.backend.retired_ids, Some(vec![MIN_HOTKEY_ID]), "{case}");
        assert!(out.receiver_retired);
        assert_eq!(out.unreleased_keys, 0);
        assert_clean(&s);
        s.backend.stuck.clear();
        assert_eq!(s.start(window(1), &mut groups).update, Update::default());
        assert_eq!(s.backend.attempts, 3);
        let closed = s.shutdown(&mut groups);
        assert!(closed.receiver_retired);
        assert_eq!(closed.unreleased_keys, 0);
    }
}

#[test]
fn failed_retirement_hands_all_unreleased_ids_to_owner_even_on_drop() {
    for direct_drop in [true, false] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        let mut groups = Groups::new();
        let r = start(&mut s, &mut groups);
        let ids = vec![MIN_HOTKEY_ID, MIN_HOTKEY_ID + 2];
        s.backend.stuck = ids.clone();
        s.backend.fail_retirement = true;
        if !direct_drop {
            let out = s.handle(r, Input::Cancel, &mut groups);
            assert!(out.receiver_retired);
            assert_eq!(out.unreleased_keys, 2);
            assert_eq!(s.backend.retired_ids.as_ref(), Some(&ids));
            assert_eq!(s.start(window(1), &mut groups).unreleased_keys, 2);
            assert_eq!(s.shutdown(&mut groups).unreleased_keys, 2);
        }
        drop(s);
        assert_eq!(rig.keys.retired_ids, Some(ids));
        assert_eq!(rig.keys.active.len(), 2);
        assert_eq!(rig.host.timer, None);
        assert_eq!(rig.host.hint, None);
    }
}

#[test]
fn direct_drop_retires_the_receiver_when_unregister_fails() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    start(&mut s, &mut Groups::new());
    s.backend.stuck = vec![MIN_HOTKEY_ID];
    drop(s);
    assert!(rig.keys.active.is_empty());
    assert_eq!(rig.keys.retired_ids, Some(vec![MIN_HOTKEY_ID]));
    assert_eq!(rig.host.timer, None);
    assert_eq!(rig.host.hint, None);
}

#[test]
fn first_timer_failure_cancels_and_releases_before_delivery() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    s.host.fail_timer = true;
    let out = s.start(window(1), &mut Groups::new());
    assert_eq!(out.update.changed.unwrap().phase, Phase::Cancelled);
    assert_eq!(s.host.arms, 1);
    assert!(!out.receiver_retired);
    assert_eq!(s.backend.retired_ids, None);
    assert_clean(&s);
}

#[test]
fn explicit_shutdown_and_drop_release_live_resources() {
    for explicit in [true, false] {
        let mut rig = Rig::default();
        let mut s = rig.session();
        let mut groups = Groups::new();
        start(&mut s, &mut groups);
        if explicit {
            let end = s.shutdown(&mut groups).update.changed.unwrap();
            assert_eq!(end.phase, Phase::Cancelled);
            assert_eq!(s.start(window(1), &mut groups), Outcome::default());
            assert_clean(&s);
        }
        drop(s);
        assert!(rig.keys.active.is_empty());
        assert_eq!(rig.host.timer, None);
        assert_eq!(rig.host.hint, None);
    }
}

#[test]
fn exhaustion_rolls_back_partial_setup_without_recycling_ids() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    s.next_id = MAX_HOTKEY_ID - 1;
    for _ in 0..2 {
        let out = s.start(window(1), &mut Groups::new());
        assert_eq!(out.update.notice, Some(Notice::PartialKeys));
        assert_eq!(out.update.changed, None);
        assert_eq!(s.backend.attempts, 2);
        assert_clean(&s);
    }
}

#[test]
fn lifecycle_interruption_during_enter_forbids_even_a_fully_rechecked_pair() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    let round = start(&mut s, &mut groups);
    let _ = s.handle(round, Input::Foreground(window(2)), &mut groups);
    s.host
        .targets
        .extend([(id(1), window(1)), (id(2), window(2))]);
    s.host.interrupted = true;
    let out = s.handle(round, press(&s, VK_RETURN), &mut groups);
    assert_eq!(s.host.checked, [id(1), id(2)]);
    assert_eq!(out.update.changed.unwrap().phase, Phase::Cancelled);
    assert!(groups.active().is_empty());
    assert_clean(&s);
}

#[test]
fn confirmed_loss_without_selection_still_retires_existing_group() {
    let mut groups = Groups::new();
    let mut rig = Rig::default();
    let mut s = rig.session();
    pair(&mut groups, 2, 3);
    let (out, change) = s.invalidate(&groups.session(), id(2), &mut groups).unwrap();
    assert_eq!(out, Outcome::default());
    assert!(matches!(change, Some(Change::Dissolved(_))));
    assert!(groups.active().is_empty());
}

#[test]
fn confirmed_loss_from_previous_round_still_retires_existing_group() {
    let mut groups = Groups::new();
    let source = groups.session();
    let mut rig = Rig::default();
    let mut s = rig.session();
    pair(&mut groups, 2, 3);
    let old = start(&mut s, &mut groups);
    let _ = s.handle(old, Input::Cancel, &mut groups);
    let current = start(&mut s, &mut groups);
    let (_, change) = s.invalidate(&source, id(2), &mut groups).unwrap();
    assert!(matches!(change, Some(Change::Dissolved(_))));
    assert_eq!(s.snapshot().unwrap().round, current);
    assert!(groups.active().is_empty());
}

#[test]
fn foreign_loss_cannot_clear_members_or_expire_the_current_round() {
    let stale = Groups::new().session();
    let mut groups = Groups::new();
    let mut rig = Rig::default();
    let mut s = rig.session();
    pair(&mut groups, 2, 3);
    let round = start(&mut s, &mut groups);
    s.host.now = 30_000;
    for n in [1, 2] {
        let result = s.invalidate(&stale, id(n), &mut groups);
        assert_eq!(result, Err(GroupError::StaleState));
    }
    assert_eq!(s.snapshot().unwrap().round, round);
    assert_eq!(groups.list_version(), 1);
    let (out, change) = s.invalidate(&groups.session(), id(2), &mut groups).unwrap();
    assert_eq!(out.update.changed.unwrap().phase, Phase::Cancelled);
    assert!(matches!(change, Some(Change::Dissolved(_))));
    assert_clean(&s);
}
