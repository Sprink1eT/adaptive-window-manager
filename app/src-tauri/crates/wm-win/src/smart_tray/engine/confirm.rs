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

    pub(super) fn remove_undo(&mut self, id: ObservedWindow) {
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
        let Some(sample) = self.verified_sample(&key, id) else {
            self.discard_sample(id);
            (self.notify)(stale());
            return;
        };
        let [_, _, w, h] = sample.frame;
        let question = format!(
            "本次运行中，为 {} 的同类新窗口使用这次试调方案？\n\n\
             只在同一显示器、工作区和缩放下，重新计算后恰好建议 {w} × {h} 才调整。尽量少改宽高，缩小前会核对应用的拖动下限。位置随新窗重算，当前窗口不动。\n\n\
             选「恢复原授权」、暂停、关闭任一选项或退出可取消。可随时停用应用。「撤销本窗」只恢复那扇窗，不改变授权。",
            sample.name
        );
        self.pending = Some(Pending::Trial(key, id, self.accepted));
        (self.notify)(Notice::TrialQuestion(question));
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
