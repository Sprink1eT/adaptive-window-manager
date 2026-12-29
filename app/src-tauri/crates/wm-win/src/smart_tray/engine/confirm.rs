//! 确认时只复核该应用唯一的试调样本。选择、确认和恢复原授权都不写窗。
use super::{current, Choice, Notice, ObservedWindow, Ordering, Pending, State};
use crate::smart_tray::rules::Layout;

const STALE: &str = "试调窗口或设置已变化，未启用。";

impl State {
    pub(super) fn discard_sample(&mut self, id: ObservedWindow) {
        if self.trials.discard(id) {
            // 候选变化只刷新按钮，不清掉上一条自动结果和手动回执。
            self.report(false);
        }
    }

    pub(super) fn withdraw_hint(&self, id: ObservedWindow) {
        if self
            .undo
            .get(&id)
            .is_some_and(|row| super::Opening::withdraw_hint(&row.opening))
        {
            // 这里只通知读端重读，不重新发布可能已被替换的旧回执。
            (self.notify)(Notice::HintWithdrawn);
        }
    }

    pub(super) fn remove_undo(&mut self, id: ObservedWindow) {
        self.withdraw_hint(id);
        self.undo.remove(&id);
        self.discard_sample(id);
    }

    fn verified_sample(&self, key: &str, id: ObservedWindow) -> Option<Layout> {
        if !self.active.contains_key(key) || self.trials.unique(key) != Some(id) {
            return None;
        }
        let sample = self.undo.get(&id)?.applied.as_ref()?;
        let now = current(sample.raw, &self.root, false).ok()?;
        let tracked = self
            .watch
            .as_ref()?
            .tracked_instance(now.snap.identity)
            .ok()?;
        (tracked == Some(id)
            && &now == sample
            && now.layout.key == key
            && self.layouts.iter().any(|r| r.matches(&now.layout))
            && self.generation.load(Ordering::Acquire) == self.accepted)
            .then_some(now.layout)
    }

    pub(super) fn request_trial(&mut self, key: String, choice: Choice<ObservedWindow>) {
        let stale = || Notice::TrialStatus(STALE);
        if self.pending.is_some() || self.trials.choice(&key) != choice {
            (self.notify)(stale());
            return;
        }
        if choice == Choice::Revert {
            self.trials.reset(&key);
            self.refresh();
            (self.notify)(Notice::TrialStatus("已恢复原授权。已打开的窗口保持不动。"));
            return;
        }
        let Choice::Offer(id) = choice else {
            (self.notify)(stale());
            return;
        };
        let (Some(sample), Some(mode)) = (self.verified_sample(&key, id), self.trials.mode())
        else {
            self.discard_sample(id);
            (self.notify)(stale());
            return;
        };
        self.pending = Some(Pending::Trial(key, id, self.accepted));
        (self.notify)(Notice::TrialQuestion(mode.question(&sample)));
    }

    pub(super) fn confirm_trial(&mut self, key: &str, id: ObservedWindow, asked: u64, yes: bool) {
        let agreed = if yes {
            self.verified_sample(key, id)
        } else {
            None
        };
        let status = if self
            .trials
            .confirm(id, agreed.as_ref(), asked, self.accepted)
        {
            self.refresh();
            "已确认刚才的试调，已打开的窗口保持不动。"
        } else if !yes {
            "已取消，原授权不变。"
        } else {
            self.discard_sample(id);
            STALE
        };
        (self.notify)(Notice::TrialStatus(status));
    }
}
