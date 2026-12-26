//! 只有主动试调和已授权的新窗可进入写入路径。撤销保留操作前的精确状态。
use super::{rules, NewWindow, Notice, State, Trial, Undo};
use crate::smart_tray::target::{current, foreground, Effect, Permit};
use crate::{window_actions::monotonic_ms, window_observation::ObservedWindow};
use std::thread;

impl State {
    pub(super) fn opened(&mut self, n: NewWindow) -> Result<(), &'static str> {
        let Some(&enabled) = self.active.get(&n.key) else {
            return Ok(());
        };
        if self.pending.is_some()
            || self.undo.contains_key(&n.window)
            || !rules::fresh(enabled, n.appeared, n.observed, monotonic_ms())
        {
            return Ok(());
        }
        // 新建事件可能先于应用自己的首次排版和激活，等它安定后再比对发现时的外框。
        thread::sleep(std::time::Duration::from_millis(60));
        let raw = foreground();
        let Ok(original) = current(raw, &self.root, true) else {
            return Ok(());
        };
        if original.snap.identity != n.identity
            || original.layout.key != n.key
            || original.layout.frame != n.frame
            || original.layout.area != n.area
        {
            return Ok(());
        }
        let Some(rule) = self.layouts.iter().find(|r| r.matches(&original.layout)) else {
            return Ok(());
        };
        let goal = rules::suggest(&original.layout)?;
        if !rule.allows(&original.layout, goal) {
            (self.notify)(Notice::Info(format!(
                "{}   ·   建议 {} × {}，未改动。切回该窗口，可用“试调当前窗”或“添加应用”快捷键。",
                original.layout.name, goal.width, goal.height
            )));
            return Ok(());
        }
        let name = original.layout.name.clone();
        match self.apply(
            n.window,
            original,
            goal,
            Some((enabled, n.appeared, n.observed)),
        )? {
            Trial::Kept => (self.notify)(Notice::Info(format!(
                "{name}   ·   没有明显改善，暂时保留原样。"
            ))),
            Trial::Adjusted(result) => {
                (self.notify)(Notice::Applied(format!("{name}   ·   {result}")))
            }
        }
        Ok(())
    }

    pub(super) fn fit(&mut self, raw: usize) -> Result<Trial, &'static str> {
        let original = current(raw, &self.root, false)?;
        if foreground() != raw {
            return Err("前台窗口已经改变。");
        }
        let goal = rules::suggest(&original.layout)?;
        // 无需改窗时直接给出结论，避免为一次保持原样而安装观察器。
        if goal == original.layout.rect() {
            return Ok(Trial::Kept);
        }
        self.start()?;
        let instance = self
            .watch
            .as_ref()
            .and_then(|w| w.tracked_instance(original.snap.identity).ok().flatten())
            .ok_or("无法确认这扇窗的身份，未调整。")?;
        self.apply(instance, original, goal, None)
    }

    fn apply(
        &mut self,
        instance: ObservedWindow,
        original: crate::smart_tray::target::Target,
        goal: wm_core::frame_geometry::Rect,
        timing: Option<(u64, u64, u64)>,
    ) -> Result<Trial, &'static str> {
        let before = &original.layout;
        if goal == before.rect() {
            return Ok(Trial::Kept);
        }
        if let Some(record) = self.undo.get(&instance) {
            if timing.is_some() || record.applied.as_ref() == Some(&original) {
                return Err("这扇窗口已有一次调整，请先撤销。");
            }
            // 旧快照不再可撤销，只有用户再次主动试调才可将手调后的当前状态作为新起点。
            self.undo.remove(&instance);
        }
        let summary = if (goal.width, goal.height) == (before.frame[2], before.frame[3]) {
            "已调整位置，大小不变".to_owned()
        } else {
            format!(
                "已调整  ·  {} × {} → {} × {}",
                before.frame[2], before.frame[3], goal.width, goal.height
            )
        };
        let Some(runtime) = &self.watch else {
            return Err("观察尚未就绪，未调整。");
        };
        let permit = Permit {
            runtime,
            instance,
            root: &self.root,
            generation: self.accepted,
            control: &self.generation,
            timing,
        };
        let entry = self.undo.entry(instance).or_insert(Undo {
            original,
            applied: None,
        });
        match permit.apply(&entry.original, goal) {
            Effect::Skipped => {
                self.undo.remove(&instance);
                Err("窗口或输入状态变化，未确认调整。")
            }
            Effect::Uncertain => {
                self.undo.remove(&instance);
                Err("无法核实最终位置，已停止。请检查该窗口。")
            }
            Effect::Pending(after) => {
                entry.applied = Some(*after);
                Err("尚未确认最终位置。可在原窗口使用“撤销本窗”核对并恢复。")
            }
            Effect::Changed(after) => {
                let exact = after.layout.rect() == goal;
                entry.applied = Some(*after);
                if !exact {
                    return Err("应用只接受了部分调整，可在该窗口使用“撤销本窗”恢复。");
                }
                Ok(Trial::Adjusted(summary))
            }
        }
    }

    pub(super) fn restore(&mut self, raw: usize) -> Result<(), &'static str> {
        let Some(runtime) = &self.watch else {
            return Err("还没有可撤销的调整。");
        };
        let now = current(raw, &self.root, false)?;
        let Some((&instance, record)) = self
            .undo
            .iter_mut()
            .find(|(_, r)| r.original.snap.identity == now.snap.identity)
        else {
            return Err("当前窗口没有可撤销的调整。");
        };
        if record.applied.as_ref() != Some(&now) || foreground() != raw {
            return Err("窗口已变化或状态不明，未覆盖当前布局。");
        }
        let permit = Permit {
            runtime,
            instance,
            root: &self.root,
            generation: self.accepted,
            control: &self.generation,
            timing: None,
        };
        let goal = record.original.layout.rect();
        match permit.apply(&now, goal) {
            Effect::Changed(after) if *after == record.original => {
                self.undo.remove(&instance);
                (self.notify)(Notice::Undone);
                Ok(())
            }
            Effect::Skipped => Err("未执行撤销。请确认当前窗口未改变，再试一次。"),
            _ => {
                self.undo.remove(&instance);
                Err("未确认完全恢复，已停止。")
            }
        }
    }
}
