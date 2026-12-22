//! 只处理绑定到一次具体绘制或热键回读的意图，禁止用组下标重定向。
use super::{GroupError, Groups, Target, WindowInstance};
use wm_core::selection::{Group, GroupRevision, Recheck};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Activate,
    Remove,
    Dissolve,
}

#[derive(Clone)]
pub(super) struct Intent {
    pub revision: GroupRevision,
    pub member: WindowInstance,
    pub action: Action,
    pub protection: Option<Vec<bool>>,
}

impl Intent {
    pub fn member(group: &Group, index: usize, remove: bool) -> Option<Self> {
        Some(Self {
            revision: group.revision.clone(),
            member: *group.members.get(index)?,
            action: if remove {
                Action::Remove
            } else {
                Action::Activate
            },
            protection: None,
        })
    }

    /// 仅使用本次已核实的实际前台，切换不能借上次成功组或标签顺序猜测。
    pub fn cycle(groups: &Groups, current: WindowInstance, back: bool) -> Option<Self> {
        let group = groups
            .active()
            .iter()
            .find(|g| g.current == Some(current))?;
        let i = group.members.iter().position(|id| *id == current)?;
        let n = group.members.len();
        Self::member(group, (i + if back { n - 1 } else { 1 }) % n, false)
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum ResultKind {
    Removed,
    Dissolved,
    Activated,
    Mismatch,
    Denied,
}

pub(super) trait Access {
    fn check(&mut self, id: WindowInstance) -> Target;
    /// 必须复核来源与最终权限。外层 None 表示未发起，内层 None 表示回读不确定。
    fn focus_and_read(&mut self, id: WindowInstance) -> Option<Option<WindowInstance>>;
}

pub(super) fn dispatch(
    groups: &mut Groups,
    action: Intent,
    io: &mut impl Access,
) -> Result<ResultKind, GroupError> {
    let group = groups
        .active()
        .iter()
        .find(|g| g.revision == action.revision)
        .ok_or(GroupError::StaleState)?;
    let id = action.member;
    if !group.members.contains(&id) {
        return Err(GroupError::MemberNotFound);
    }
    if action.action == Action::Dissolve {
        // 成员关闭、权限不明或保护状态改变时，旧确认不能解散已变化的组。
        let Some(flags) = action.protection else {
            return Ok(ResultKind::Denied);
        };
        if flags.len() != group.members.len() {
            return Ok(ResultKind::Denied);
        }
        for (&member, private) in group.members.iter().zip(flags) {
            let expected = if private {
                Target::Protected(member)
            } else {
                Target::Ordinary(member)
            };
            if io.check(member) != expected {
                return Ok(ResultKind::Denied);
            }
        }
        groups.dissolve(&action.revision)?;
        return Ok(ResultKind::Dissolved);
    }
    let checked = io.check(id);
    if let Some(flags) = action.protection {
        let index = group
            .members
            .iter()
            .position(|&m| m == id)
            .ok_or(GroupError::MemberNotFound)?;
        if flags.len() != group.members.len()
            || flags[index] != matches!(checked, Target::Protected(_))
        {
            return Ok(ResultKind::Denied);
        }
    }
    if !matches!(checked,Target::Ordinary(actual)|Target::Protected(actual) if actual==id) {
        return Ok(ResultKind::Denied);
    }
    if action.action == Action::Remove {
        groups.remove(&action.revision, id, Recheck::Verified)?;
        return Ok(ResultKind::Removed);
    }
    let Some(read) = io.focus_and_read(id) else {
        return Ok(ResultKind::Denied);
    };
    groups.observe_foreground(read)?;
    Ok(if read == Some(id) {
        ResultKind::Activated
    } else {
        ResultKind::Mismatch
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_core::{
        auto_fit_policy::WindowId,
        selection::{Event, Selection, Setup},
    };
    fn id(n: u64) -> WindowInstance {
        WindowInstance {
            window_id: WindowId::new(n).unwrap(),
            generation: 1,
        }
    }
    fn two() -> Groups {
        let mut groups = Groups::new();
        let mut s = Selection::default();
        for (a, b) in [(1, 2), (3, 4)] {
            let one = Target::Ordinary(id(a));
            let two = Target::Protected(id(b));
            let r = s
                .start(0, one, Setup::Ready, &groups)
                .changed
                .unwrap()
                .round;
            s.apply(r, 1, Event::Foreground(two), &mut groups);
            let checked = [(id(a), one), (id(b), two)].into();
            s.apply(r, 2, Event::Enter(&checked, Some(id(b))), &mut groups);
        }
        groups
    }
    struct Fake {
        target: Target,
        read: Option<WindowInstance>,
        checks: usize,
        calls: Vec<WindowInstance>,
    }
    impl Access for Fake {
        fn check(&mut self, _: WindowInstance) -> Target {
            self.checks += 1;
            self.target
        }
        fn focus_and_read(&mut self, id: WindowInstance) -> Option<Option<WindowInstance>> {
            self.calls.push(id);
            Some(self.read)
        }
    }
    fn fake() -> Fake {
        Fake {
            target: Target::Protected(id(3)),
            read: Some(id(3)),
            checks: 0,
            calls: vec![],
        }
    }

    #[test]
    fn only_current_group_cycles_and_removal_never_activates() {
        let mut g = two();
        let mut io = fake();
        let first = g.active()[0].clone();
        assert!(Intent::cycle(&g, id(1), false).is_none());
        assert!(Intent::cycle(&g, id(99), true).is_none());
        let action = Intent::cycle(&g, id(4), false).unwrap();
        assert_eq!(
            dispatch(&mut g, action.clone(), &mut io),
            Ok(ResultKind::Activated)
        );
        assert_eq!(io.calls, [id(3)]);
        assert_eq!(g.active()[1].current, Some(id(3)));
        assert_eq!(
            dispatch(&mut g, action, &mut io),
            Err(GroupError::StaleState)
        );
        assert_eq!(io.checks, 1);
        let remove = Intent::member(&g.active()[1], 0, true).unwrap();
        dispatch(&mut g, remove, &mut io).unwrap();
        assert_eq!(io.calls, [id(3)]);
        assert_eq!(g.active(), [first]);
    }

    #[test]
    fn stale_foreign_or_uncertain_target_never_gets_focus() {
        let mut g = two();
        let mut io = fake();
        let mut forged = Intent::member(&g.active()[1], 0, false).unwrap();
        forged.member = id(2);
        assert_eq!(
            dispatch(&mut g, forged, &mut io),
            Err(GroupError::MemberNotFound)
        );
        let foreign = Intent::member(&two().active()[1], 0, false).unwrap();
        assert_eq!(
            dispatch(&mut g, foreign, &mut io),
            Err(GroupError::StaleState)
        );
        assert_eq!(io.checks, 0);
        let action = Intent::cycle(&g, id(4), true).unwrap();
        for target in [
            Target::Elevated,
            Target::Unknown,
            Target::Ordinary(id(1)),
            Target::FullscreenBlocked,
        ] {
            io.target = target;
            assert_eq!(
                dispatch(&mut g, action.clone(), &mut io),
                Ok(ResultKind::Denied)
            );
        }
        g.invalidate(&g.session(), id(4)).unwrap();
        assert_eq!(
            dispatch(&mut g, action, &mut io),
            Err(GroupError::StaleState)
        );
        assert!(io.calls.is_empty());
    }

    #[test]
    fn foreground_mismatch_projects_only_real_readback_across_groups() {
        let mut g = two();
        let mut io = fake();
        io.read = Some(id(2));
        let action = Intent::cycle(&g, id(4), false).unwrap();
        assert_eq!(dispatch(&mut g, action, &mut io), Ok(ResultKind::Mismatch));
        assert_eq!(g.active()[0].current, Some(id(2)));
        assert_eq!(g.active()[1].current, None);
        assert_eq!(g.list_version(), 3);
    }

    #[test]
    fn only_live_unchanged_group_is_dissolved_without_activation() {
        struct Probe(bool);
        impl Access for Probe {
            fn check(&mut self, id: WindowInstance) -> Target {
                if self.0 {
                    Target::Ordinary(id)
                } else {
                    Target::Unknown
                }
            }
            fn focus_and_read(&mut self, _: WindowInstance) -> Option<Option<WindowInstance>> {
                panic!("解散不申请前台")
            }
        }
        let mut g = two();
        let first = g.active()[0].clone();
        let mut request = Intent::member(&g.active()[1], 1, true).unwrap();
        request.action = Action::Dissolve;
        request.protection = Some(vec![false, false]);
        assert_eq!(
            dispatch(&mut g, request.clone(), &mut Probe(false)),
            Ok(ResultKind::Denied)
        );
        g.observe_foreground(Some(id(3))).unwrap();
        assert_eq!(
            dispatch(&mut g, request.clone(), &mut Probe(true)),
            Err(GroupError::StaleState)
        );
        request.revision = g.active()[1].revision.clone();
        request.protection = Some(vec![true, false]);
        assert_eq!(
            dispatch(&mut g, request.clone(), &mut Probe(true)),
            Ok(ResultKind::Denied)
        );
        request.protection = Some(vec![false, false]);
        assert_eq!(
            dispatch(&mut g, request.clone(), &mut Probe(true)),
            Ok(ResultKind::Dissolved)
        );
        assert_eq!(
            dispatch(&mut g, request, &mut Probe(true)),
            Err(GroupError::StaleState)
        );
        assert_eq!(g.active(), [first]);
    }

    #[test]
    fn review_stale_menu_must_not_remove_after_protection_changed() {
        let mut g = two();
        let before = g.active().to_vec();
        let mut action = Intent::member(&g.active()[1], 0, true).unwrap();
        action.protection = Some(vec![false, false]);
        let mut io = fake();
        assert_eq!(dispatch(&mut g, action, &mut io), Ok(ResultKind::Denied));
        assert_eq!(g.active(), before);
        assert!(io.calls.is_empty());
    }
}
