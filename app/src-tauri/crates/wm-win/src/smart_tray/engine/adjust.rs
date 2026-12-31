//! 只有主动试调和已授权的新窗可进入写入路径。撤销保留操作前的精确状态。
use super::{rules, NewWindow, Notice, Selection, State, Trial, Undo};
use crate::smart_tray::target::{current, foreground, Effect, Permit, Target};
use crate::smart_tray::trials::ApprovedTrial;
use crate::tray_session::UnchangedReason::{self, BelowMinimum, SameFrame};
use crate::{window_actions::monotonic_ms, window_observation::ObservedWindow};
use std::{sync::atomic::Ordering, thread};

const TOO_SMALL: &str = "建议低于应用的尺寸下限，未调整。";

pub(super) enum RestoreError {
    Skipped(&'static str),
    Unconfirmed,
}

impl RestoreError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Skipped(reason) => reason,
            Self::Unconfirmed => "未确认完全恢复，已停止。",
        }
    }
}

enum Source<'a> {
    Manual,
    Smart((u64, u64, u64)),
    Opening((u64, u64, u64), Option<&'a ApprovedTrial>),
}

impl State {
    pub(super) fn opened(&mut self, n: NewWindow) -> Result<(), &'static str> {
        // 仅限制自动路径。单独授权、试调替代和全局许可都不能覆盖始终跳过。
        if self.memory.skips(&n.key) {
            return Ok(());
        }
        let general = self.scope.start(&n.key, &self.layouts);
        let Some(enabled) = self.active.get(&n.key).copied().or(general) else {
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
        let hwnd = n.identity.hwnd();
        let Some(original) = crate::smart_tray::write_check::read_opening(
            hwnd.0 as usize,
            foreground,
            || crate::window_snapshot::verify_window_identity(hwnd, &n.identity).is_ok(),
            |raw| current(raw, &self.root, true).ok(),
        ) else {
            return Ok(());
        };
        if original.snap.identity != n.identity
            || original.layout.key != n.key
            || original.layout.frame != n.frame
            || original.layout.area != n.area
        {
            return Ok(());
        }
        let timing = (enabled, n.appeared, n.observed);
        if general.is_some() {
            return self.smart(n.window, original, timing);
        }
        let Some(index) = self
            .layouts
            .iter()
            .position(|r| r.matches(&original.layout))
        else {
            return Ok(());
        };
        // 明确选择后的每个分支都就此结束，即使这次无法执行也不能退回原授权。
        if let Some(trial) = self.trials.approved(&n.key).cloned() {
            let [_, _, w, h] = original.layout.frame;
            let [aw, ah] = trial.rule.size;
            let result = self.open_trial(n.window, original, timing, &trial);
            let details = result.is_ok().then(|| (
                trial.rule.name.as_str(),
                format!("起始 {w} × {h}    本次认可 {aw} × {ah}\r\n按新窗重新判断，只在相同显示条件下使用。")
            ));
            let status = result
                .map(|(text, reason)| (format!("本次试调 · {text}"), reason))
                .map_err(|text| format!("本次试调 · {text}"));
            self.report_automatic(status, details, None, n.window);
            return Ok(());
        }
        let rule = &self.layouts[index];
        let goal = rules::suggest(&original.layout)?;
        let before = original.layout.clone();
        let status = if !rule.allows(&before, goal) {
            (rule.skipped_resize_note(&before, goal), None)
        } else if goal == before.rect() {
            ("保留原样  ·  没有明显改善".to_owned(), Some(SameFrame))
        } else {
            match self.apply(n.window, original, goal, Source::Opening(timing, None))? {
                Some(result) => (result, None),
                None => (TOO_SMALL.to_owned(), Some(BelowMinimum)),
            }
        };
        // 写前复核、写入及回读均已结束。排队中有用户操作时不再追加对照。
        let comparison = if self.generation.load(Ordering::Acquire) == self.accepted {
            self.layouts[index].comparison(&before, goal)
        } else {
            None
        };
        self.report_automatic(
            Ok(status),
            comparison.map(|note| (before.name.as_str(), note)),
            None,
            n.window,
        );
        Ok(())
    }

    fn smart(
        &mut self,
        instance: ObservedWindow,
        original: Target,
        timing: (u64, u64, u64),
    ) -> Result<(), &'static str> {
        use crate::smart_tray::{minimum, scope};
        let before = original.layout.clone();
        if crate::is_shared_app_host(&before.name) || !minimum::display_matches(&original) {
            return Ok(());
        }
        let goal = scope::proposal(&before)?;
        let (status, detail, reason) = if goal == before.rect() {
            (
                "保留原样  ·  没有明显改善".to_owned(),
                "按当前屏幕和窗口外框判断，暂时不用再调。".to_owned(),
                Some(SameFrame),
            )
        } else {
            match self.apply(instance, original, goal, Source::Smart(timing))? {
                // 全局路径只在可见框回读与目标完全相同时返回成功。
                Some(status) => (status, super::Opening::change(before.rect(), goal), None),
                None => (
                    TOO_SMALL.into(),
                    "保留了打开时的大小和位置。".to_owned(),
                    Some(BelowMinimum),
                ),
            }
        };
        self.report_automatic(
            Ok((status, reason)),
            Some((&before.name, detail)),
            Some(&before.key),
            instance,
        );
        Ok(())
    }

    fn open_trial(
        &mut self,
        instance: ObservedWindow,
        original: Target,
        timing: (u64, u64, u64),
        trial: &ApprovedTrial,
    ) -> Result<(String, Option<UnchangedReason>), &'static str> {
        let before = &original.layout;
        let goal = trial.suggest(before)?;
        if !trial.rule.matches(before) || !trial.rule.same_display(before) {
            return Ok((trial.rule.skipped_resize_note(before, goal), None));
        }
        if goal == before.rect() {
            return Ok(("保留原样  ·  没有明显改善".into(), Some(SameFrame)));
        }
        let result = self.apply(
            instance,
            original,
            goal,
            Source::Opening(timing, Some(trial)),
        )?;
        Ok(match result {
            Some(status) => (status, None),
            None => (
                "未调整  ·  应用下限内没有合适的建议".into(),
                Some(BelowMinimum),
            ),
        })
    }

    pub(super) fn fit(&mut self, raw: usize) -> Result<Trial, &'static str> {
        let original = current(raw, &self.root, false)?;
        if foreground() != raw {
            return Err("前台窗口已经改变。");
        }
        let goal = rules::suggest_trial(&original.layout, self.trials.less_resize())?;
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
        self.apply(instance, original, goal, Source::Manual)?
            .map(Trial::Adjusted)
            .ok_or(TOO_SMALL)
    }

    // 仅 Effect::BelowMinimum 返回 None。授权拦截为 Some，余量不足或未知为 Err。
    // 调用方按分支记录匿名原因，不解析原生文案。
    fn apply(
        &mut self,
        instance: ObservedWindow,
        original: Target,
        goal: wm_core::frame_geometry::Rect,
        source: Source<'_>,
    ) -> Result<Option<String>, &'static str> {
        use crate::smart_tray::minimum;
        let smart = matches!(source, Source::Smart(_));
        let (timing, trial) = match source {
            Source::Smart(timing) => (Some(timing), None),
            Source::Manual => (None, None),
            Source::Opening(timing, trial) => (Some(timing), trial),
        };
        let before = &original.layout;
        if let Some(record) = self.undo.get(&instance) {
            if timing.is_some() || record.applied.as_ref() == Some(&original) {
                return Err("这扇窗口已有一次调整，请先撤销。");
            }
            // 旧快照不再可撤销，只有用户再次主动试调才可将手调后的当前状态作为新起点。
            self.remove_undo(instance);
        }
        let check = if smart {
            minimum::strict(before.rect(), goal)
        } else {
            minimum::policy(
                self.trials.check_minimum(),
                self.trials.less_resize(),
                timing.is_some() && trial.is_none(),
                before.rect(),
                goal,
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
            strict_display: smart,
            timing,
        };
        let entry = self.undo.entry(instance).or_insert(Undo {
            original,
            applied: None,
            opening: Default::default(),
        });
        match permit.apply(&entry.original, goal, check, trial) {
            Effect::OutsideTrial(reason) => {
                self.undo.remove(&instance);
                Ok(Some(reason))
            }
            Effect::BelowMinimum => {
                self.undo.remove(&instance);
                Ok(None)
            }
            Effect::Skipped(reason) => {
                self.undo.remove(&instance);
                Err(reason)
            }
            Effect::Uncertain => {
                self.undo.remove(&instance);
                Err("无法核实最终位置，已停止。请检查该窗口。")
            }
            Effect::Pending(after) => {
                entry.applied = Some(*after);
                Err("尚未确认最终位置。可在原窗口使用“撤销本窗”核对并恢复。")
            }
            Effect::Changed(after, requested) => {
                let exact = after.layout.rect() == requested;
                entry.applied = Some(*after);
                if !exact {
                    return Err("应用只接受了部分调整，可在该窗口使用“撤销本窗”恢复。");
                }
                let [_, _, w, h] = entry.original.layout.frame;
                if (requested.width, requested.height) == (w, h) {
                    return Ok(Some("已调整位置，大小不变".to_owned()));
                }
                if timing.is_none() && self.generation.load(Ordering::Acquire) == self.accepted {
                    let before = &entry.original.layout;
                    if let (Some(after), Some(app)) = (
                        entry.applied.as_ref(),
                        self.layouts.iter().find(|r| r.matches(before)),
                    ) {
                        if self.active.contains_key(&before.key)
                            && self
                                .trials
                                .offer(instance, app, before, requested, &after.layout)
                        {
                            self.report(false);
                        }
                    }
                }
                let result = if requested == goal {
                    "已调整"
                } else {
                    "已按下限重算并调整"
                };
                Ok(Some(format!(
                    "{result}  ·  {w} × {h} → {} × {}",
                    requested.width, requested.height
                )))
            }
        }
    }

    pub(super) fn restore(&mut self, raw: usize) -> Result<(), &'static str> {
        if self.watch.is_none() {
            return Err("还没有可撤销的调整。");
        }
        let now = current(raw, &self.root, false)?;
        let Some((&instance, record)) = self
            .undo
            .iter_mut()
            .find(|(_, r)| r.original.snap.identity == now.snap.identity)
        else {
            return Err("当前窗口没有可撤销的调整。");
        };
        if record.applied.as_ref() != Some(&now) || foreground() != raw {
            self.withdraw_hint(instance);
            self.discard_sample(instance);
            return Err("窗口已变化或状态不明，未覆盖当前布局。");
        }
        self.restore_checked(instance, now, None)
            .map_err(RestoreError::message)?;
        (self.notify)(Notice::Undone);
        Ok(())
    }

    pub(super) fn restore_checked(
        &mut self,
        instance: ObservedWindow,
        now: Target,
        selection: Option<Selection>,
    ) -> Result<(), RestoreError> {
        let missing = || RestoreError::Skipped("还没有可撤销的调整。");
        let runtime = self.watch.as_ref().ok_or_else(missing)?;
        let record = self.undo.get(&instance).ok_or_else(missing)?;
        let permit = Permit {
            runtime,
            instance,
            root: &self.root,
            generation: self.accepted,
            control: &self.generation,
            strict_display: selection.is_some(),
            timing: None,
        };
        let goal = record.original.layout.rect();
        // 撤销只恢复已核实的原始快照，不询问、不替换目标。
        let effect = match selection {
            Some(selection) => permit.restore_from_menu(&now, goal, selection),
            None => permit.apply(&now, goal, None, None),
        };
        match effect {
            Effect::Changed(after, _) if *after == record.original => {
                let restored = self.recent.restored(&record.opening, goal);
                self.remove_undo(instance);
                if let Some(receipt) = restored {
                    (self.notify)(Notice::Automatic(receipt));
                }
                Ok(())
            }
            Effect::Skipped(_) => {
                self.withdraw_hint(instance);
                Err(RestoreError::Skipped(
                    "未执行撤销。请确认当前窗口未改变，再试一次。",
                ))
            }
            _ => {
                self.remove_undo(instance);
                Err(RestoreError::Unconfirmed)
            }
        }
    }
}
