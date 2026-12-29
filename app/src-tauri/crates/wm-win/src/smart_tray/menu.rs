//! 菜单打开后可能收到窗口变更。文字和动作取自同一份快照，不能用序号回查应用列表。
use super::recent::UndoTicket;
use super::scope::Exception;
use super::trials::{Choice, TrialButton};
use std::collections::HashMap;

pub(super) mod secondary;
pub(super) mod undo;

#[derive(Clone)]
pub struct Row<W> {
    pub key: String,
    pub approved_size: [i32; 2],
    pub enabled: bool,
    pub button: TrialButton<W>,
    pub name: String,
    pub trial_size: Option<[i32; 2]>,
}

impl<W> Row<W> {
    pub fn label(&self, active: bool) -> String {
        let state = if !self.enabled {
            "已停用"
        } else if !active {
            "待恢复"
        } else if matches!(self.button.choice, Choice::Revert) {
            "本次试调"
        } else {
            "智能适配"
        };
        let [w, h] = self.approved_size;
        format!("{state}       {}       已认可 {w} × {h}", self.name)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action<W> {
    Manage,
    Status,
    UndoLast(UndoTicket),
    Exception(Exception),
    Trial(String, W),
    Toggle,
    Scope(bool),
    Exit,
}

pub fn exceptions<W>(actions: Vec<Exception>) -> Vec<(String, Action<W>)> {
    actions
        .into_iter()
        .map(|action| {
            let verb = if action.restore {
                "恢复适配"
            } else {
                "本次跳过"
            };
            (
                format!("{verb}    {}", action.name),
                Action::Exception(action),
            )
        })
        .collect()
}

pub fn items<W: Copy>(
    rows: &[Row<W>],
    active: bool,
    ready: bool,
    broad: bool,
    exceptions: Vec<Exception>,
) -> Vec<(String, Action<W>)> {
    let mut menu = vec![("打开适窗".into(), Action::Manage)];
    if active && ready && broad {
        menu.extend(self::exceptions(exceptions));
    }
    if active && ready {
        // 不展示路径或内部键，同名程序无法让用户判断授权对象。
        let mut names = HashMap::new();
        for row in rows {
            *names.entry(row.name.to_lowercase()).or_insert(0) += 1;
        }
        for row in rows {
            let (Choice::Offer(id), Some([w, h])) = (row.button.choice, row.trial_size) else {
                continue;
            };
            if !row.enabled || names.get(&row.name.to_lowercase()) != Some(&1) {
                continue;
            }
            menu.push((
                format!("用这次试调…    {}    {w} × {h}", row.name),
                Action::Trial(row.key.clone(), id),
            ));
        }
    }
    if (broad || !rows.is_empty()) && (active || ready) {
        let label = if active {
            "暂停适配"
        } else {
            "恢复适配"
        };
        menu.push((label.into(), Action::Toggle));
    }
    // 暂停期间先让用户明确恢复已有规则。空列表在结束全局适配后没有可恢复的规则。
    if ready {
        if broad {
            let label = if rows.is_empty() {
                "结束全局适配"
            } else {
                "结束全局适配（保留应用列表）"
            };
            menu.push((label.into(), Action::Scope(false)));
        } else if active || rows.is_empty() {
            menu.push(("开启全局智能适配…".into(), Action::Scope(true)));
        }
    }
    menu.push(("退出适窗".into(), Action::Exit));
    menu
}

// 仅完整回滚的冲突和无效配置可从首页修复。未释放占键、存储和未知错误须展示原生详情。
pub fn start_on_home(hosted: bool, tray_ready: bool, key_error: Option<&str>) -> bool {
    hosted && tray_ready && matches!(key_error, None | Some("invalid" | "rejected"))
}

// 左键和右键的「打开适窗」共用入口。停止期间只允许找回原生面板完成退出。
pub fn open_default(page: Option<&dyn Fn()>, stopping: bool, panel: impl FnOnce()) {
    match page {
        Some(open) if !stopping => open(),
        _ => panel(),
    }
}

// 主程序把原生工具保留为固定的备用入口，管理页不可用时仍能从右键菜单找回。
pub fn with_status<W>(
    mut items: Vec<(String, Action<W>)>,
    hosted: bool,
) -> Vec<(String, Action<W>)> {
    if hosted {
        if let Some((_, entry @ Action::Manage)) = items.first_mut() {
            *entry = Action::Status;
            items.insert(1, ("试调和快捷键（原生面板）".into(), Action::Manage));
        }
    }
    items
}

// 菜单也会派发暂停、选项变更等消息，过期的选择不能反向切换授权。
pub fn picked<W>(
    items: Vec<(String, Action<W>)>,
    index: Option<usize>,
    unchanged: bool,
) -> Option<Action<W>> {
    let (_, action) = items.into_iter().nth(index?)?;
    match action {
        Action::Manage | Action::Status | Action::Exit => Some(action),
        _ if !unchanged => None,
        _ => Some(action),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_keeps_incomplete_rollback_and_storage_errors_visible() {
        for error in [None, Some("rejected"), Some("invalid")] {
            assert!(start_on_home(true, true, error));
            assert!(!start_on_home(false, true, error));
            assert!(!start_on_home(true, false, error));
        }
        for error in ["restart_required", "failed", "unavailable", "unknown"] {
            assert!(!start_on_home(true, true, Some(error)));
        }
    }

    #[test]
    fn open_uses_the_shared_page_only_when_the_host_can_accept_it() {
        let page = std::cell::Cell::new(false);
        let open = || page.set(true);
        let mut panel = false;
        open_default(Some(&open), false, || panel = true);
        assert!(page.take() && !panel);
        open_default(None, false, || panel = true);
        assert!(panel);
        panel = false;
        open_default(Some(&open), true, || panel = true);
        assert!(panel && !page.get());
    }

    #[test]
    fn hosted_default_opens_the_page_and_keeps_native_tools_available() {
        let tray = || items::<u32>(&[], false, true, false, vec![]);
        assert_eq!(with_status(tray(), false), tray());
        let hosted = || with_status(tray(), true);
        assert_eq!(hosted()[0], ("打开适窗".into(), Action::Status));
        assert_eq!(
            hosted()[1],
            ("试调和快捷键（原生面板）".into(), Action::Manage)
        );
        assert_eq!(&hosted()[2..], &tray()[1..]);
        assert_eq!(picked(hosted(), Some(0), false), Some(Action::Status));
        assert_eq!(picked(hosted(), Some(1), false), Some(Action::Manage));
        assert_eq!(picked(hosted(), Some(2), false), None);
    }

    fn row(key: &str, name: &str, id: u32) -> Row<u32> {
        Row {
            key: key.into(),
            approved_size: [660, 500],
            enabled: true,
            button: TrialButton {
                choice: Choice::Offer(id),
                ..TrialButton::UNSELECTED
            },
            name: name.into(),
            trial_size: Some([783, 686]),
        }
    }

    #[test]
    fn selection_binds_the_offered_window_and_app_even_if_candidates_change() {
        let mut rows = [row("one", "A&B.exe", 11), row("two", "second.exe", 22)];
        let snapshot = items(&rows, true, true, false, vec![]);
        assert!(rows[0].label(true).contains("已认可 660 × 500"));
        assert_eq!(snapshot[1].0, "用这次试调…    A&B.exe    783 × 686");
        assert_eq!(snapshot[2].1, Action::Trial("two".into(), 22));
        assert_eq!(snapshot[3].1, Action::Toggle);
        assert_eq!(snapshot[4].1, Action::Scope(true));
        assert_eq!(snapshot[5].1, Action::Exit);

        rows[0].button.choice = Choice::Offer(33);
        rows.swap(0, 1);
        assert_eq!(
            items(&rows, true, true, false, vec![])[1].1,
            Action::Trial("two".into(), 22)
        );
        assert_eq!(
            picked(snapshot, Some(1), true),
            Some(Action::Trial("one".into(), 11))
        );
    }

    #[test]
    fn all_windows_can_pause_even_without_saved_rules() {
        assert_eq!(
            items::<u32>(&[], true, true, true, vec![])[1].1,
            Action::Toggle
        );
        assert_eq!(
            items::<u32>(&[], false, true, true, vec![])[1].0,
            "恢复适配"
        );
    }

    #[test]
    fn only_a_current_active_broad_menu_can_change_a_named_exception() {
        let mut scope = super::super::scope::Scope::default();
        scope.approved = true;
        scope.refresh(false, 1);
        scope.judged(Some(("first", "alpha.exe")));
        let options = |s: &super::super::scope::Scope| s.actions(&[], |_| true);
        let shown =
            |s: &super::super::scope::Scope| items::<u32>(&[], true, true, true, options(s));
        let home = || exceptions::<u32>(options(&scope));
        assert_eq!(home(), shown(&scope)[1..2]);
        assert_eq!(picked(home(), None, true), None);
        assert_eq!(picked(home(), Some(0), false), None);
        assert_eq!(shown(&scope)[1].0, "本次跳过    alpha.exe");
        assert_eq!(picked(shown(&scope), Some(1), false), None);
        let Some(Action::Exception(action)) = picked(home(), Some(0), true) else {
            panic!()
        };
        assert!(scope.choose(action, &[], |_| true, 2));
        assert_eq!(exceptions::<u32>(options(&scope)), shown(&scope)[1..2]);
        assert_eq!(shown(&scope)[1].0, "恢复适配    alpha.exe");
        for (active, ready, broad) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            assert!(items::<u32>(&[], active, ready, broad, options(&scope))
                .iter()
                .all(|(_, a)| !matches!(a, Action::Exception(_))));
        }
    }

    #[test]
    fn tray_consent_pause_and_revoke_bind_distinct_intents() {
        use Action::*;
        let empty = |active, broad| items::<u32>(&[], active, true, broad, vec![]);
        assert_eq!(picked(empty(true, false), Some(1), true), Some(Scope(true)));
        assert_eq!(picked(empty(true, false), Some(1), false), None);
        assert_eq!(picked(empty(true, false), None, true), None);
        for active in [true, false] {
            let list = empty(active, true);
            assert_eq!(list[0].1, Manage);
            assert_eq!(list[1].1, Toggle);
            assert_eq!(list[2].1, Scope(false));
            assert_eq!(list[3].1, Exit);
            assert_eq!(picked(list, Some(2), false), None);
            for broad in [true, false] {
                let busy = items::<u32>(&[], active, false, broad, vec![]);
                assert!(busy.iter().all(|(_, a)| !matches!(a, Scope(_))));
                assert!(active || busy.iter().all(|(_, a)| *a != Toggle));
            }
        }
        let rows = [row("known", "known.exe", 99)];
        let paused = items(&rows, false, true, false, vec![]);
        assert!(paused.iter().all(|(_, a)| !matches!(a, Scope(true))));
        let paused_all = items(&rows, false, true, true, vec![]);
        assert_eq!(
            paused_all[2],
            ("结束全局适配（保留应用列表）".into(), Scope(false))
        );
        // 从暂停的全局范围退出，空列表下可重新明确请求授权。
        assert_eq!(empty(false, false)[1].1, Scope(true));
    }

    #[test]
    fn daily_menu_has_no_ambiguous_inactive_or_approved_actions() {
        use Action::*;
        assert_eq!(
            items::<u32>(&[], true, true, false, vec![]),
            [
                ("打开适窗".into(), Manage),
                ("开启全局智能适配…".into(), Scope(true)),
                ("退出适窗".into(), Exit)
            ]
        );
        let daily = [
            ("打开适窗".into(), Manage),
            ("暂停适配".into(), Toggle),
            ("开启全局智能适配…".into(), Scope(true)),
            ("退出适窗".into(), Exit),
        ];
        let mut rows = [row("one", "Äpp.exe", 11), row("two", "äpp.EXE", 22)];
        assert_eq!(items(&rows, true, true, false, vec![]), daily);
        rows[1].button.choice = Choice::Unavailable;
        assert_eq!(items(&rows, true, true, false, vec![]), daily);
        rows[1].name = "other.exe".into();
        assert_eq!(items(&rows, true, false, false, vec![]).len(), 3);
        let paused = items(&rows, false, true, false, vec![]);
        assert_eq!(paused.len(), 3);
        assert_eq!(paused[1], ("恢复适配".into(), Toggle));
        rows[0].enabled = false;
        assert_eq!(items(&rows, true, true, false, vec![]), daily);
        rows[0].enabled = true;
        rows[0].button.choice = Choice::Revert;
        assert_eq!(items(&rows, true, true, false, vec![]), daily);
        rows[0].button.choice = Choice::Offer(11);
        rows[0].trial_size = None;
        assert_eq!(items(&rows, true, true, false, vec![]), daily);
    }

    #[test]
    fn cancel_unknown_command_and_changed_settings_do_not_select_a_trial_or_exit() {
        let snapshot = || items(&[row("one", "app.exe", 11)], true, true, false, vec![]);
        assert_eq!(picked(snapshot(), None, true), None);
        assert_eq!(picked(snapshot(), Some(5), true), None);
        assert_eq!(picked(snapshot(), Some(1), false), None);
        assert_eq!(picked(snapshot(), Some(2), false), None);
        assert_eq!(picked(snapshot(), Some(3), false), None);
        assert_eq!(picked(snapshot(), Some(4), false), Some(Action::Exit));
    }
}
