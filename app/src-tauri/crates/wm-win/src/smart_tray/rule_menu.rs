//! 名称只供核对。引擎使用整条规则和授权状态比对，序号只在一次原生菜单内有效。
use super::{rules::Rule, scope::Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Disable,
    Enable,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub rule: Rule,
    pub operation: Operation,
    status: &'static str,
}

impl Pick {
    pub fn label(&self) -> String {
        let verb = match self.operation {
            Operation::Disable => "停用",
            Operation::Enable => "重新启用",
            Operation::Remove => "移除",
        };
        let [w, h] = self.rule.size;
        format!(
            "{verb}    {}    {}    {w} × {h}",
            self.rule.name, self.status
        )
    }
    pub fn prompt(&self) -> Option<String> {
        let name = &self.rule.name;
        let [w, h] = self.rule.size;
        Some(match self.operation {
            Operation::Enable => format!(
                "重新启用 {name} 的单独适配？\n\n保留原授权 {w} × {h} 和原显示条件。只评估此后的新窗口。暂停中还需另外恢复自动适配。"
            ),
            Operation::Remove => format!(
                "移除 {name} 的单独适配规则（{w} × {h}）？\n\n本次运行会继续跳过该应用。下次启动如有全局许可且没有例外，可能重新评估该应用。"
            ),
            Operation::Disable => return None,
        })
    }
}

pub fn choices(
    rules: &[Rule],
    scope: &Scope,
    public: impl Fn(&str) -> bool,
    excluded: impl Fn(&str) -> bool,
    blocked: impl Fn(&str) -> bool,
) -> Vec<Pick> {
    let mut items = Vec::new();
    for rule in rules {
        if !scope.undo_name(&rule.key, &rule.name, rules)
            || !public(&rule.name)
            || rule.key.bytes().any(|b| b.is_ascii_uppercase())
        {
            continue;
        }
        let skipped = excluded(&rule.key);
        let held = rule.enabled && blocked(&rule.key);
        let status = if skipped {
            "始终跳过"
        } else if held {
            "待确认"
        } else if rule.enabled {
            "已启用"
        } else {
            "已停用"
        };
        let mut add = |operation| {
            items.push(Pick {
                rule: rule.clone(),
                operation,
                status,
            })
        };
        if !skipped && (!rule.enabled || held) {
            add(Operation::Enable);
        }
        if rule.enabled {
            add(Operation::Disable);
        }
        add(Operation::Remove);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart_tray::rules::Layout;
    #[test]
    fn shared_slot_invalidates_a_pending_menu_even_when_mode_repeats() {
        use crate::tray_session::{channel, Mode};
        use std::sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            Arc,
        };
        let (reader, publisher) = channel(|| {});
        let generation = Arc::new(AtomicU64::new(0));
        publisher.route.attach(generation.clone(), || true);
        let live = Arc::new(AtomicBool::new(true));
        for mode in [
            Mode::Manual,
            Mode::Global,
            Mode::Paused,
            Mode::Disabled,
            Mode::Listed,
        ] {
            publisher.publish(Some(mode), true);
            let response = reader.request_rules(live.clone()).unwrap();
            let menu = publisher.route.take().unwrap();
            assert_eq!(
                reader.request_exclusions(live.clone()).unwrap_err(),
                "conflict"
            );
            assert!(menu
                .valid(generation.load(Ordering::Acquire), mode, false)
                .is_ok());
            // 原生面板在菜单打开后往返改动，即使当前内容一致也不再提交。
            let stale = generation.fetch_add(2, Ordering::AcqRel) + 2;
            assert_eq!(menu.valid(stale, mode, false), Err("conflict"));
            menu.finish("conflict");
            assert_eq!(response.recv().unwrap(), "conflict");
        }
        let _reply = reader.request_rules(live.clone()).unwrap();
        let menu = publisher.route.take().unwrap();
        live.store(false, Ordering::Release);
        assert_eq!(menu.current(menu.generation), Err("unavailable"));
        drop(menu);
        let _reply = reader
            .request_rules(Arc::new(AtomicBool::new(true)))
            .unwrap();
        let menu = publisher.route.take().unwrap();
        publisher.route.disconnect();
        assert_eq!(menu.current(menu.generation), Err("unavailable"));
    }

    fn example(tag: u8, name: &str) -> Rule {
        let layout = Layout {
            key: format!("app_{tag:032x}"),
            name: name.into(),
            class: "Blank".into(),
            monitor: "mon_0000000000000000".into(),
            dpi: 96,
            area: [0, 0, 1920, 1040],
            frame: [100, 100, 780, 530],
        };
        Rule::approved(&layout, layout.rect())
    }

    #[test]
    fn real_selection_is_bound_to_the_verified_rule_not_just_its_label() {
        let first = example(1, "Blank.exe");
        let menu = |r: &Rule, held, excluded| {
            choices(
                std::slice::from_ref(r),
                &Scope::default(),
                |_| true,
                |_| excluded,
                |_| held || excluded,
            )
        };
        let picks = menu(&first, false, false);
        assert_eq!(picks[0].label(), "停用    Blank.exe    已启用    780 × 530");
        assert!(picks[0].prompt().is_none());
        assert!(picks[1].prompt().unwrap().contains("下次启动如有全局许可"));
        let held = menu(&first, true, false);
        assert!(held[0].label().contains("待确认"));
        assert!(held[0].prompt().unwrap().contains("重新启用 Blank.exe"));
        assert!(!held.contains(&picks[0]));
        let excluded = menu(&first, false, true);
        assert_eq!(excluded.len(), 2);
        assert_eq!(excluded[0].operation, Operation::Disable);
        assert_eq!(excluded[1].operation, Operation::Remove);
        let other = menu(&example(2, "Blank.exe"), false, false);
        assert_eq!(picks[0].label(), other[0].label());
        assert!(!other.contains(&picks[0]));
        let mut changed = first;
        changed.enabled = false;
        let disabled = menu(&changed, false, false);
        assert_eq!(disabled[0].operation, Operation::Enable);
        assert!(!disabled.contains(&picks[1]));
        assert!(!disabled.contains(&held[0]));
        changed.size[0] += 1;
        assert!(!menu(&changed, false, false).contains(&disabled[0]));
    }

    #[test]
    fn skips_unverified_private_ambiguous_or_unsafe_labels() {
        let rules = [
            "Blank.exe",
            "BLANK.exe",
            "private.exe",
            "wwahost.exe",
            "ApplicationFrameHost.exe",
            "a\u{202e}b.exe",
            "visible.exe",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| example(i as u8, name))
        .collect::<Vec<_>>();
        let visible =
            |scope: &Scope| choices(&rules, scope, |s| s != "private.exe", |_| false, |_| false);
        let mut scope = Scope::default();
        assert_eq!(visible(&scope).len(), 2);
        assert_eq!(visible(&scope)[0].rule.name, "visible.exe");
        scope.approved = true;
        scope.refresh(false, 1);
        scope.judged(Some(("other", "Visible.exe")));
        assert!(visible(&scope).is_empty());
    }
}

// 只在当前规则菜单或确认框的调用栈内保存意图。Windows 模态框允许重入，
// 退出不能嵌套弹窗，也不能被原确认框随后返回的“确定”覆盖。
#[derive(Debug, PartialEq, Eq)]
pub enum Interrupt<T> {
    Revoked,
    Exit,
    Remove(T),
}

pub struct Dialog<T> {
    open: std::cell::Cell<bool>,
    pending: std::cell::Cell<Option<Interrupt<T>>>,
}
impl<T> Dialog<T> {
    pub const fn new() -> Self {
        Self {
            open: std::cell::Cell::new(false),
            pending: std::cell::Cell::new(None),
        }
    }
    pub fn active(&self) -> bool {
        self.open.get()
    }
    pub fn interrupt(&self, action: Interrupt<T>) {
        let next = match (self.pending.take(), action) {
            (Some(Interrupt::Exit), _) => Interrupt::Exit,
            (_, next) => next,
        };
        self.pending.set(Some(next));
    }
    pub fn run<R>(&self, show: impl FnOnce() -> R) -> Result<R, Interrupt<T>> {
        self.open.set(true);
        let answer = show();
        self.open.set(false);
        match self.pending.take() {
            Some(action) => Err(action),
            None => Ok(answer),
        }
    }
}

#[test]
fn exit_during_reenable_discards_late_yes_and_cannot_replay_on_reopen() {
    let dialog = Dialog::new();
    let result = dialog.run(|| {
        assert!(dialog.active());
        dialog.interrupt(Interrupt::Exit);
        dialog.interrupt(Interrupt::Revoked);
        true
    });
    assert!(!dialog.active());
    assert_eq!(result, Err(Interrupt::Exit));
    assert_eq!(dialog.run(|| true), Ok(true));
    assert_eq!(
        dialog.run(|| {
            dialog.interrupt(Interrupt::Remove("first"));
            true
        }),
        Err(Interrupt::Remove("first"))
    );
    assert_eq!(
        dialog.run(|| {
            dialog.interrupt(Interrupt::Revoked);
            true
        }),
        Err(Interrupt::Revoked)
    );
}
