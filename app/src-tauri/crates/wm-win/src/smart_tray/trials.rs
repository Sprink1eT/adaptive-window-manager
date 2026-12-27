//! 试调候选只引用原有撤销记录的窗口代次。确认后只留显示条件和宽高，不保留坐标或下限。
use super::rules::{suggest_trial, Layout, Rule};
use std::{collections::HashMap, hash::Hash};
use wm_core::frame_geometry::Rect;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice<W> {
    Unavailable,
    Offer(W),
    Revert,
}

#[derive(Clone, Copy)]
pub struct TrialButton<W> {
    pub choice: Choice<W>,
    pub hint: &'static str,
}

impl<W> TrialButton<W> {
    pub const UNSELECTED: Self = Self {
        choice: Choice::Unavailable,
        hint: "选中应用，查看同类新窗口能否用这次试调。",
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrialMode {
    EnlargeOnly,
    CheckedResize,
}

impl TrialMode {
    // 同一组认可宽高对另一扇窗可能意味着缩小，提供确认和最终写入都要逐轴比较。
    fn permits(self, before: Rect, goal: Rect) -> bool {
        self == Self::CheckedResize
            || (goal.width >= before.width
                && goal.height >= before.height
                && (goal.width > before.width || goal.height > before.height))
    }

    pub fn question(self, sample: &Layout) -> String {
        let [_, _, w, h] = sample.frame;
        let policy = match self {
            Self::EnlargeOnly => "按默认方案重算，只允许放大。宽高都不能缩小，至少一项变大。",
            Self::CheckedResize => "尽量少改宽高，缩小前会核对应用的拖动下限。",
        };
        format!(
            "本次运行中，为 {} 的同类新窗口使用这次试调方案？\n\n\
             只在同一显示器、工作区和缩放下，重新计算后恰好建议 {w} × {h} 才调整。{policy}不符合就保持原样，不改用原授权。位置随新窗重算，当前窗口不动。\n\n\
             选「恢复原授权」、暂停、更改任一选项或退出可取消。可随时停用应用。「撤销本窗」只恢复那扇窗，不改变授权。",
            sample.name
        )
    }
}

// 临时选择与原授权分开，不序列化。重算和写前过滤都使用确认时的模式。
#[derive(Clone)]
pub struct ApprovedTrial {
    pub rule: Rule,
    mode: TrialMode,
}

impl ApprovedTrial {
    pub fn suggest(&self, before: &Layout) -> Result<Rect, &'static str> {
        suggest_trial(before, self.mode == TrialMode::CheckedResize)
    }

    pub fn check(&self, before: &Layout, goal: Rect) -> Result<(), String> {
        if !self.rule.accepts_trial(before, goal) {
            return Err(format!(
                "未调整  ·  建议 {} × {} 与认可尺寸不同",
                goal.width, goal.height
            ));
        }
        if !self.mode.permits(before.rect(), goal) {
            return Err("未调整  ·  只允许放大，宽高都不能缩小".into());
        }
        Ok(())
    }
}

pub struct Trials<W> {
    less: bool,
    check: bool,
    samples: HashMap<W, String>,
    approved: HashMap<String, ApprovedTrial>,
}

impl<W: Copy + Eq + Hash> Trials<W> {
    pub fn new() -> Self {
        Self {
            less: false,
            check: false,
            samples: HashMap::new(),
            approved: HashMap::new(),
        }
    }

    pub fn less_resize(&self) -> bool {
        self.less
    }

    pub fn check_minimum(&self) -> bool {
        self.check
    }

    pub fn mode(&self) -> Option<TrialMode> {
        match (self.less, self.check) {
            (false, false) => Some(TrialMode::EnlargeOnly),
            (true, true) => Some(TrialMode::CheckedResize),
            _ => None,
        }
    }

    // 返回是否撤回实际生效的临时授权。只有候选消失时，不清空其他应用的自动结果。
    pub fn options(&mut self, less: bool, check: bool) -> bool {
        if (less, check) == (self.less, self.check) {
            return false;
        }
        self.less = less;
        self.check = check;
        let changed = !self.approved.is_empty();
        self.clear();
        changed
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.approved.clear();
    }

    pub fn reset(&mut self, key: &str) {
        self.samples.retain(|_, k| k != key);
        self.approved.remove(key);
    }

    // 只从主动试调成功分支调用。原有应用授权仅证明应用已启用，不能替用户确认新尺寸。
    pub fn offer(
        &mut self,
        id: W,
        app: &Rule,
        before: &Layout,
        goal: Rect,
        after: &Layout,
    ) -> bool {
        if !self
            .mode()
            .is_some_and(|mode| mode.permits(before.rect(), goal))
            || !app.matches(before)
            || self.approved.contains_key(&app.key)
            || !before.same_context(after)
            || after.rect() != goal
            || before.frame[2..] == after.frame[2..]
        {
            return false;
        }
        self.samples.insert(id, app.key.clone());
        true
    }

    // 关闭窗口或撤销只影响未消费的候选，不替用户切换已确认的方案。
    pub fn discard(&mut self, id: W) -> bool {
        self.samples.remove(&id).is_some()
    }

    pub fn unique(&self, key: &str) -> Option<W> {
        let mut items = self.samples.iter().filter(|(_, k)| *k == key);
        let (&first, _) = items.next()?;
        items.next().is_none().then_some(first)
    }

    pub fn choice(&self, key: &str) -> Choice<W> {
        if self.approved.contains_key(key) {
            Choice::Revert
        } else if let Some(id) = self.unique(key) {
            Choice::Offer(id)
        } else {
            Choice::Unavailable
        }
    }

    // 按钮和提示共用同一份状态。仅在不可选时解释原因，点击后的窗口复核仍由工作线程处理。
    pub fn button(&self, app: &Rule, paused: bool) -> TrialButton<W> {
        let choice = self.choice(&app.key);
        let enlarge = self.mode() == Some(TrialMode::EnlargeOnly);
        let hint = match choice {
            Choice::Offer(_) if enlarge => "点「用这次试调…」核对尺寸，确认后只放大同类新窗口。",
            Choice::Revert if enlarge => "此应用已启用这次试调，本次运行只放大同类新窗口。",
            Choice::Offer(_) => "点「用这次试调…」核对尺寸，确认后才用于同类新窗口。",
            Choice::Revert => "此应用已启用这次试调，仅在本次运行中对同类新窗口生效。",
            Choice::Unavailable if !app.enabled => "此应用已停用，启用后才能为新窗口选择试调结果。",
            Choice::Unavailable if paused => "自动适配已暂停，恢复后才能为新窗口选择试调结果。",
            Choice::Unavailable if self.samples.values().any(|key| key == &app.key) => {
                "这款应用有多扇试调窗口，只剩一扇时才能确认。"
            }
            Choice::Unavailable if enlarge => {
                "试调只放大窗口时，可在这里确认。大小合适就保留原样。"
            }
            Choice::Unavailable if !self.less => "还需勾选「试调时少改宽高」，再试调一次。",
            Choice::Unavailable if !self.check => {
                "还需勾选「缩小前向应用核对尺寸下限」，再试调一次。"
            }
            Choice::Unavailable => "暂无改过大小的试调可用，窗口合适就保留原样。",
        };
        TrialButton { choice, hint }
    }

    // 只有紧接着确认、复核仍指向原窗口时才能生效。关掉再打开选项也不能复活确认框。
    pub fn confirm(&mut self, id: W, agreed: Option<&Layout>, asked: u64, answered: u64) -> bool {
        let (Some(after), Some(mode)) = (agreed, self.mode()) else {
            return false;
        };
        if asked.wrapping_add(1) != answered || self.unique(&after.key) != Some(id) {
            return false;
        }
        self.discard(id);
        self.approved.insert(
            after.key.clone(),
            ApprovedTrial {
                rule: Rule::approved(after, after.rect()),
                mode,
            },
        );
        true
    }

    pub fn approved(&self, key: &str) -> Option<&ApprovedTrial> {
        self.approved.get(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart_tray::rules::{coords, suggest, suggest_trial};

    fn example() -> (Layout, Rule, Layout) {
        let before = Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "sample.exe".into(),
            class: "Main".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            area: [0, 0, 1024, 720],
            dpi: 96,
            frame: [22, 12, 980, 695],
        };
        let app = Rule::approved(&before, suggest(&before).unwrap());
        let after = Layout {
            frame: [120, 12, 783, 686],
            ..before.clone()
        };
        (before, app, after)
    }

    fn shows(button: TrialButton<i32>, choice: Choice<i32>, reason: &str) {
        assert_eq!(button.choice, choice);
        assert!(button.hint.contains(reason), "{}", button.hint);
    }

    fn small() -> (Layout, Rule, Layout) {
        let (mut before, app, _) = example();
        before.area = [0, 0, 1920, 1040];
        before.frame = [60, 55, 360, 300];
        let after = Layout {
            frame: coords(suggest(&before).unwrap()),
            ..before.clone()
        };
        (before, app, after)
    }

    #[test]
    fn default_enlargement_is_offered_only_after_a_complete_resize() {
        let (before, app, after) = small();
        let mut state = Trials::new();
        let goal = after.rect();
        assert!(goal.width > before.frame[2] && goal.height > before.frame[3]);
        assert!(state.offer(1, &app, &before, goal, &after));
        shows(state.button(&app, false), Choice::Offer(1), "只放大");
        assert!(state.approved(&app.key).is_none());
        assert!(!state.confirm(1, None, 1, 2));
        assert!(state.approved(&app.key).is_none());
        assert!(state.confirm(1, Some(&after), 3, 4));
        shows(state.button(&app, false), Choice::Revert, "只放大");
        assert!(!state.less_resize() && !state.check_minimum());
        let question = state.mode().unwrap().question(&after);
        assert!(question.contains("只允许放大") && !question.contains("下限"));
        assert!(question.contains(&format!("{} × {}", goal.width, goal.height)));
        assert!(question.contains("不改用原授权"));
        assert!(!state.discard(1));
        assert!(state.approved(&app.key).is_some());
    }

    #[test]
    fn default_opening_recomputes_and_rejects_even_one_pixel_of_shrinkage() {
        let (before, _, after) = small();
        let goal = after.rect();
        let app = Rule::approved(&before, goal);
        let mut state = Trials::new();
        assert!(state.offer(1, &app, &before, goal, &after));
        assert!(state.confirm(1, Some(&after), 3, 4));
        let trial = state.approved(&app.key).unwrap();
        assert_eq!(trial.suggest(&before), suggest(&before));

        // 假设新窗建议恰好吻合。只检查授权边界，不要求算法总是算出同一个尺寸。
        let (w, h) = (goal.width, goal.height);
        for (width, height, allowed) in [
            (w - 1, h - 1, true),
            (w, h - 1, true),
            (w - 1, h, true),
            (w + 1, h - 1, false),
            (w - 1, h + 1, false),
            (w, h, false),
        ] {
            let opening = Layout {
                frame: [3, 3, width, height],
                ..before.clone()
            };
            assert_eq!(trial.suggest(&opening), suggest(&opening));
            assert!(app.allows(&opening, goal));
            let result = trial.check(&opening, goal);
            assert_eq!(result.is_ok(), allowed, "{width} × {height}");
            if !allowed {
                assert!(result.unwrap_err().contains("只允许放大"));
            }
            assert_eq!(
                Trials::new().offer(1, &app, &opening, goal, &after),
                allowed
            );
        }

        for different in [
            Rect {
                width: w - 1,
                ..goal
            },
            Rect {
                height: h - 1,
                ..goal
            },
        ] {
            assert!(trial
                .check(&before, different)
                .unwrap_err()
                .contains("与认可尺寸不同"));
        }
        let mut scaled = before;
        scaled.dpi += 1;
        assert!(trial.check(&scaled, goal).is_err());
    }

    #[test]
    fn default_offer_requires_the_same_enabled_app_exact_readback_and_unique_window() {
        let (before, mut app, after) = small();
        let mut state = Trials::new();
        let goal = after.rect();
        for (less, check) in [(true, false), (false, true)] {
            state.options(less, check);
            assert!(!state.offer(1, &app, &before, goal, &after));
        }
        state.options(false, false);
        app.enabled = false;
        assert!(!state.offer(1, &app, &before, goal, &after));
        app.enabled = true;
        let mut same_name = app.clone();
        same_name.key = format!("app_{}", "2".repeat(32));
        assert!(!state.offer(1, &same_name, &before, goal, &after));
        for axis in 0..4 {
            let mut partial = after.clone();
            partial.frame[axis] -= 1;
            assert!(!state.offer(1, &app, &before, goal, &partial));
        }
        let mut changed = after.clone();
        changed.class.push('2');
        assert!(!state.offer(1, &app, &before, goal, &changed));
        assert_eq!(state.choice(&app.key), Choice::Unavailable);
        assert!(state.offer(1, &app, &before, goal, &after));
        assert_eq!(state.choice(&same_name.key), Choice::Unavailable);
        assert!(state.offer(2, &app, &before, goal, &after));
        shows(state.button(&app, false), Choice::Unavailable, "多扇");
        assert!(!state.confirm(1, Some(&after), 5, 6));
        assert!(state.discard(1));
        assert!(!state.confirm(1, Some(&after), 5, 6));
        assert!(!state.confirm(2, Some(&after), 5, 7));
        assert!(state.discard(2));
        assert!(!state.confirm(2, Some(&after), 7, 8));
    }

    #[test]
    fn trial_button_tracks_the_selected_app_and_missing_options() {
        let (before, mut app, after) = example();
        let mut state = Trials::new();
        shows(TrialButton::UNSELECTED, Choice::Unavailable, "选中应用");
        app.enabled = false;
        shows(state.button(&app, false), Choice::Unavailable, "已停用");
        app.enabled = true;
        shows(state.button(&app, true), Choice::Unavailable, "已暂停");
        for (less, check, missing) in [
            (
                false,
                false,
                "试调只放大窗口时，可在这里确认。大小合适就保留原样。",
            ),
            (true, false, "「缩小前向应用核对尺寸下限」"),
            (false, true, "「试调时少改宽高」"),
        ] {
            state.options(less, check);
            shows(state.button(&app, false), Choice::Unavailable, missing);
        }
        state.options(true, true);
        assert!(state.offer(1, &app, &before, after.rect(), &after));
        let mut other = app.clone();
        other.key = format!("app_{}", "2".repeat(32));
        shows(state.button(&other, false), Choice::Unavailable, "保留原样");
        shows(state.button(&app, false), Choice::Offer(1), "确认后");
        assert!(state.discard(1));
        shows(state.button(&app, false), Choice::Unavailable, "暂无");
    }

    #[test]
    fn only_one_exact_resize_can_be_confirmed_and_never_reused() {
        let (before, mut app, after) = example();
        let goal = after.rect();
        let mut state = Trials::new();
        for (less, check) in [(false, false), (true, false), (false, true)] {
            state.options(less, check);
            assert!(!state.offer(1, &app, &before, goal, &after));
        }
        state.options(true, true);
        app.enabled = false;
        assert!(!state.offer(1, &app, &before, goal, &after));
        app.enabled = true;
        assert!(!state.offer(1, &app, &before, before.rect(), &after));
        let moved = Layout {
            frame: [23, 12, 980, 695],
            ..before.clone()
        };
        assert!(!state.offer(1, &app, &before, moved.rect(), &moved));
        assert!(state.offer(1, &app, &before, goal, &after));
        assert_eq!(state.choice(&app.key), Choice::Offer(1));
        assert!(state.approved(&app.key).is_none());
        assert!(!state.confirm(1, None, 8, 9));
        shows(state.button(&app, false), Choice::Offer(1), "确认后");
        assert!(state.offer(2, &app, &before, goal, &after));
        shows(state.button(&app, false), Choice::Unavailable, "多扇");
        assert!(!state.confirm(1, Some(&after), 8, 9));
        assert!(state.discard(2));
        shows(state.button(&app, false), Choice::Offer(1), "确认后");
        assert!(!state.confirm(2, Some(&after), 8, 9));
        assert!(!state.confirm(1, Some(&after), 8, 10));
        assert!(state.confirm(1, Some(&after), 8, 9));
        shows(state.button(&app, false), Choice::Revert, "已启用");
        assert!(!state.discard(1));
        let trial = state.approved(&app.key).unwrap();
        assert!(state
            .mode()
            .unwrap()
            .question(&after)
            .contains("核对应用的拖动下限"));
        assert_eq!(trial.suggest(&before), suggest_trial(&before, true));
        assert!(trial.check(&before, goal).is_ok());
        state.reset(&app.key);
        shows(state.button(&app, false), Choice::Unavailable, "暂无");
        assert!(!state.confirm(1, Some(&after), 10, 11));
        assert!(state.approved(&app.key).is_none());
    }

    #[test]
    fn an_offer_does_not_transfer_to_a_replacement_window_with_identical_size() {
        let (before, app, after) = example();
        let mut state = Trials::new();
        state.options(true, true);
        assert!(state.offer(1, &app, &before, after.rect(), &after));
        let picked = state.choice(&app.key);
        assert!(state.discard(1));
        assert!(state.offer(2, &app, &before, after.rect(), &after));
        assert_ne!(state.choice(&app.key), picked);
        assert!(!state.confirm(1, Some(&after), 4, 5));
        assert_eq!(state.choice(&app.key), Choice::Offer(2));
    }

    #[test]
    fn changing_either_option_pausing_or_revoking_clears_both_trial_modes() {
        for (both, (before, app, after)) in [(true, example()), (false, small())] {
            for approved in [true, false] {
                for stop in 0..5 {
                    let mut state = Trials::new();
                    state.options(both, both);
                    assert!(state.offer(1, &app, &before, after.rect(), &after));
                    if approved {
                        assert!(state.confirm(1, Some(&after), 1, 2));
                    }
                    assert!(!state.options(both, both));
                    match stop {
                        0 | 1 => assert_eq!(state.options(stop == 0, stop == 1), approved),
                        2 => assert_eq!(state.options(!both, !both), approved),
                        3 => state.clear(),
                        _ => state.reset(&app.key),
                    }
                    state.options(both, both);
                    assert_eq!(state.choice(&app.key), Choice::Unavailable);
                    assert!(!state.confirm(1, Some(&after), 3, 4));
                }
            }
        }
    }

    #[test]
    fn old_approval_and_position_only_exception_do_not_match_a_trial() {
        let (before, app, after) = example();
        let natural = suggest_trial(&before, true).unwrap();
        assert_eq!(coords(natural), [143, 14, 737, 682]);
        let ordinary = suggest(&before).unwrap();
        assert!(app.allows(&before, ordinary));
        assert!(!app.allows(&before, natural));
        let trial = Rule::approved(&after, after.rect());
        assert!(!trial.accepts_trial(&before, natural));
        assert!(!trial.accepts_trial(&before, ordinary));
        assert!(!trial.accepts_trial(&before, before.rect()));
        let mut computed = after.rect();
        computed.x += 1;
        assert!(trial.accepts_trial(&before, computed));
        for i in [2, 3] {
            let mut near = coords(computed);
            near[i] += 1;
            let candidate = Layout {
                frame: near,
                ..before.clone()
            };
            assert!(!trial.accepts_trial(&before, candidate.rect()));
        }
        let mut altered = before.clone();
        altered.area[1] -= 1;
        assert!(!trial.accepts_trial(&altered, computed));
        altered = before.clone();
        altered.monitor.push('1');
        assert!(!trial.accepts_trial(&altered, computed));
        altered = before.clone();
        altered.dpi = 120;
        assert!(!trial.accepts_trial(&altered, computed));
        altered = before.clone();
        altered.class.push('2');
        assert!(!trial.accepts_trial(&altered, computed));
    }
}
