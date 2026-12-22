use super::*;

#[test]
fn enter_projects_verified_foreground_into_new_group() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut groups = Groups::new();
    let r = start(&mut s, &mut groups);
    let _ = s.handle(r, Input::Foreground(window(2)), &mut groups);
    s.host
        .targets
        .extend([(id(1), window(1)), (id(2), window(2))]);
    s.host.foreground = Some(id(2));
    let out = s.handle(r, press(&s, VK_RETURN), &mut groups);
    assert_eq!(out.update.changed.unwrap().phase, Phase::Confirmed);
    assert_eq!(groups.active()[0].current, Some(id(2)));
    assert_clean(&s);
}

#[test]
fn resident_back_to_back_rounds_ignore_old_enter_and_retire_only_the_closed_group() {
    let mut rig = Rig::default();
    let mut s = rig.session();
    let mut g = Groups::new();
    let source = g.session();
    let mut previous = None;
    for (a, b) in [(1, 2), (3, 4)] {
        let r = s.start(window(a), &mut g).update.changed.unwrap().round;
        let _ = s.handle(r, Input::Foreground(window(b)), &mut g);
        s.host
            .targets
            .extend([(id(a), window(a)), (id(b), Target::Protected(id(b)))]);
        s.host.foreground = Some(id(b));
        if let Some(enter) = previous {
            assert_eq!(s.handle(r, enter, &mut g), Outcome::default());
            assert_eq!(g.active().len(), 1);
        }
        let enter = press(&s, VK_RETURN);
        assert_eq!(
            s.handle(r, enter, &mut g).update.changed.unwrap().phase,
            Phase::Confirmed
        );
        previous = Some(enter);
        assert_clean(&s);
    }
    assert_eq!(g.active().len(), 2);
    assert_eq!(g.active()[0].current, None);
    let second = g.active()[1].clone();
    assert_eq!(second.current, Some(id(4)));
    let (_, loss) = s.invalidate(&source, id(1), &mut g).unwrap();
    assert!(matches!(loss, Some(Change::Dissolved(_))));
    assert_eq!(g.active(), [second]);
    assert_clean(&s);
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
