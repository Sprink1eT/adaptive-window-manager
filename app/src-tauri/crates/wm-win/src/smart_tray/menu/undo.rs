//! 托盘菜单和首页的原生菜单共用。前台用于检查用户是否切走，永远不用它寻找撤销目标。
use super::{Action, UndoTicket};
use std::time::{Duration, Instant};

pub type Offer = (String, UndoTicket);

pub fn label(name: &str) -> String {
    format!("撤销上次自动调整    {name}")
}

pub fn insert<W>(items: &mut Vec<(String, Action<W>)>, (name, ticket): Offer) {
    items.insert(1, (label(&name), Action::UndoLast(ticket)));
}

// 在系统菜单返回的瞬间封存输入。只可交给一次撤销，排队迟到也不重放。
pub struct Selection {
    foreground: usize,
    input: u32,
    at: Instant,
    lease: Option<crate::tray_session::control::undo::Lease>,
}

impl Selection {
    pub fn capture(opened: usize, current: usize, input: Option<u32>) -> Option<Self> {
        let input = input?;
        (opened != 0 && opened == current).then(|| Self {
            foreground: opened,
            input,
            at: Instant::now(),
            lease: None,
        })
    }

    #[cfg(windows)]
    pub fn with_page(mut self, request: &crate::tray_session::control::Request) -> Self {
        self.lease = Some(request.undo_lease());
        self
    }

    pub fn valid(&self, foreground: usize, input: Option<u32>) -> bool {
        self.lease.as_ref().is_none_or(|lease| lease.valid())
            && self.foreground == foreground
            && input == Some(self.input)
            && self.at.elapsed() < Duration::from_secs(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        smart_tray::{
            menu,
            recent::{Opening, Recent},
            scope::Scope,
        },
        tray_session::AutomaticOutcome::*,
    };

    #[test]
    fn only_the_same_confirmed_receipt_survives_a_menu_selection() {
        let mut recent = Recent::default();
        let record = |recent: &mut Recent, outcome| {
            recent.replace(
                outcome,
                "同一条文案".into(),
                Some(("A&B.exe", "相同尺寸".into())),
            )
        };
        assert!(recent.undo_ticket().is_none());
        recent.replace(Adjusted, "不带应用信息".into(), None);
        assert!(recent.undo_ticket().is_none());
        let first = record(&mut recent, Adjusted);
        let snapshot = |recent: &Recent| {
            let mut items = menu::items::<u32>(&[], true, true, true, vec![]);
            insert(
                &mut items,
                ("A&B.exe".into(), recent.undo_ticket().unwrap()),
            );
            menu::with_status(items, true)
        };
        let items = snapshot(&recent);
        let plan = menu::secondary::plan(&items).unwrap();
        assert_eq!(plan.direct, [0, 1, 2, 3]);
        assert_eq!(items[2].0, "撤销上次自动调整    A&B.exe");
        assert_eq!(menu::picked(snapshot(&recent), None, true), None);
        assert_eq!(menu::picked(snapshot(&recent), Some(2), false), None);
        let Some(Action::UndoLast(ticket)) = menu::picked(items, Some(2), true) else {
            panic!()
        };
        assert!(ticket.matches(&first));
        assert_eq!(recent.undo_ticket().as_ref(), Some(&ticket));

        let same_app = record(&mut recent, Adjusted);
        assert!(first.upgrade().is_none());
        assert!(!ticket.matches(&same_app));
        assert_ne!(recent.undo_ticket().as_ref(), Some(&ticket));
        assert!(Opening::withdraw_hint(&same_app));
        assert!(recent.undo_ticket().is_none());
        for outcome in [Unchanged(None), Unconfirmed, Restored] {
            record(&mut recent, Adjusted);
            record(&mut recent, outcome);
            assert!(recent.undo_ticket().is_none());
        }
        recent.clear();
        assert!(recent.undo_ticket().is_none());
    }

    #[test]
    fn menu_choice_does_not_follow_new_focus_or_survive_new_input_or_delay() {
        assert!(Selection::capture(0, 0, Some(4)).is_none());
        assert!(Selection::capture(5, 6, Some(4)).is_none());
        assert!(Selection::capture(5, 5, None).is_none());
        let mut choice = Selection::capture(5, 5, Some(4)).unwrap();
        assert!(choice.valid(5, Some(4)));
        assert!(!choice.valid(6, Some(4)));
        assert!(!choice.valid(5, None));
        assert!(!choice.valid(5, Some(5)));
        choice.at -= Duration::from_secs(1);
        assert!(!choice.valid(5, Some(4)));
    }

    #[test]
    fn name_must_be_safe_and_unambiguous_even_for_an_existing_receipt() {
        let mut scope = Scope::default();
        scope.approved = true;
        scope.refresh(false, 1);
        assert!(scope.undo_name("one", "A&B.exe", &[]));
        for name in [
            "",
            "folder/app.exe",
            "ApplicationFrameHost.exe",
            "A\u{202e}B.exe",
        ] {
            assert!(!scope.undo_name("one", name, &[]));
        }
        scope.judged(Some(("one", "A&B.exe")));
        assert!(scope.undo_name("one", "A&B.exe", &[]));
        assert!(!scope.undo_name("two", "A&B.exe", &[]));
        scope.judged(Some(("two", "a&b.EXE")));
        assert!(!scope.undo_name("one", "A&B.exe", &[]));
        assert!(!scope.undo_name("two", "a&b.EXE", &[]));
    }
}
