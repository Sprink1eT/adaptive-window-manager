//! 只改变托盘右键菜单的层级。两层叶子都指向弹出前同一份动作快照。
use super::Action;

pub struct Plan {
    pub direct: Vec<usize>,
    pub more: Vec<usize>,
    pub exit: usize,
}

pub fn plan<W>(items: &[(String, Action<W>)]) -> Option<Plan> {
    let ((_, Action::Exit), commands) = items.split_last()? else {
        return None;
    };
    let mut direct = Vec::new();
    let mut more = Vec::new();
    for (index, (_, action)) in commands.iter().enumerate() {
        match action {
            // Scope 只为最近一次可核实的全局评估提供一项本次跳过。
            Action::Exception(app) if app.restore => more.push(index),
            Action::Trial(..) | Action::Scope(false) => more.push(index),
            Action::Exit => return None,
            Action::Manage
            | Action::Status
            | Action::UndoLast(_)
            | Action::Exception(_)
            | Action::Toggle
            | Action::Scope(true) => direct.push(index),
        }
    }
    Some(Plan {
        direct,
        more,
        exit: commands.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart_tray::{menu, scope::Scope};

    #[test]
    fn long_lists_keep_one_named_skip_and_preserve_every_snapshot_index() {
        let mut scope = Scope::default();
        scope.approved = true;
        scope.refresh(false, 1);
        for i in 0..32 {
            scope.judged(Some((&format!("app{i}"), &format!("item{i}.exe"))));
            let skip = scope.actions(&[], |_| true).remove(0);
            assert!(!skip.restore && scope.choose(skip, &[], |_| true, 2));
        }
        scope.judged(Some(("latest", "A&B.exe")));
        let snapshot = || {
            let rows = menu::items(&[], true, true, true, scope.actions(&[], |_| true));
            let mut rows = menu::with_status(rows, true);
            rows.insert(3, ("用这次试调…".into(), Action::Trial("other".into(), 9)));
            rows
        };
        let items = snapshot();
        let Plan { direct, more, exit } = plan(&items).unwrap();
        assert_eq!(direct.len(), 4); // 两个入口、本次跳过、暂停
        assert_eq!(items[direct[2]].0, "本次跳过    A&B.exe");
        assert_eq!(items[direct[3]].1, Action::Toggle);
        assert_eq!(items[exit].1, Action::Exit);
        assert_eq!(more.len(), 34);
        let mut all = [direct, more.clone(), vec![exit]].concat();
        all.sort_unstable();
        assert_eq!(all, (0..items.len()).collect::<Vec<_>>());
        assert_eq!(
            menu::picked(snapshot(), Some(more[0]), true),
            Some(Action::Trial("other".into(), 9))
        );
        assert_eq!(items[*more.last().unwrap()].1, Action::Scope(false));
        assert!(more
            .iter()
            .all(|&i| menu::picked(snapshot(), Some(i), false).is_none()));

        let Some(Action::Exception(restore)) = menu::picked(items, Some(more[1]), true) else {
            panic!("应当是第一款已跳过的应用");
        };
        assert!(restore.restore);
        scope.judged(Some(("newer", "next.exe")));
        assert!(!scope.choose(restore, &[], |_| true, 3));
    }

    #[test]
    fn enablement_and_standalone_entry_do_not_need_an_empty_submenu() {
        for hosted in [false, true] {
            for ready in [false, true] {
                let rows = menu::items::<u32>(&[], false, ready, false, vec![]);
                let items = menu::with_status(rows, hosted);
                let plan = plan(&items).unwrap();
                assert!(plan.more.is_empty());
                assert_eq!(plan.direct, (0..plan.exit).collect::<Vec<_>>());
                assert_eq!(items[0].0, "打开适窗");
                assert_eq!(items.iter().any(|(_, a)| *a == Action::Scope(true)), ready);
            }
        }
        let paused = menu::items::<u32>(&[], false, true, true, vec![]);
        let plan = plan(&paused).unwrap();
        assert_eq!(paused[plan.direct[1]].1, Action::Toggle);
        assert_eq!(paused[plan.more[0]].1, Action::Scope(false));
    }
}
