//! 本次运行中用户单独授予的权限。不把观察到的应用加进规则或例外。
use super::rules::{coords, suggest, suggest_trial, Layout, Rule};
use std::collections::HashSet;
use wm_core::frame_geometry::Rect;

#[derive(Default)]
pub(super) struct Scope {
    pub approved: bool,
    since: Option<u64>,
    removed: HashSet<String>,
}

impl Scope {
    pub fn refresh(&mut self, paused: bool, now: u64) {
        self.since = (self.approved && !paused).then_some(now);
    }

    pub fn remove(&mut self, key: &str) {
        // 用户刚刚移除的授权不能因重新开启或恢复而变成默认放行。
        self.removed.insert(key.to_owned());
    }

    pub fn start(&self, key: &str, rules: &[Rule]) -> Option<u64> {
        let since = self.since?;
        // 只按身份判定优先级，不用 matches。停用或窗口类型不符也必须走原有边界。
        (!self.removed.contains(key) && !rules.iter().any(|r| r.key == key)).then_some(since)
    }

    pub fn observing(&self) -> bool {
        self.since.is_some()
    }
}

// 只采用超过内核改善门槛的建议。优先保留宽高，单轴最多缩小五分之一，
// 总面积最多减少四分之一。极小工具窗若要放大超过三倍也留给用户试调。
fn moderate(before: Rect, goal: Rect) -> bool {
    let within =
        |a: i32, b: i32| i64::from(b) * 5 >= i64::from(a) * 4 && i64::from(b) <= i64::from(a) * 3;
    let area = |r: Rect| i128::from(r.width) * i128::from(r.height);
    within(before.width, goal.width)
        && within(before.height, goal.height)
        && area(goal) * 4 >= area(before) * 3
}

pub(super) fn proposal(before: &Layout) -> Result<Rect, &'static str> {
    let start = before.rect();
    let goal = suggest_trial(before, true)?;
    if start == goal {
        return Ok(start);
    }
    if !moderate(start, goal) {
        return Err("保留原样  ·  这次要改动的尺寸较多");
    }
    let proposed = Layout {
        frame: coords(goal),
        ..before.clone()
    };
    if suggest(&proposed)? != goal || suggest_trial(&proposed, true)? != goal {
        return Err("保留原样  ·  还不能确定合适的尺寸和位置");
    }
    Ok(goal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "sample.exe".into(),
            class: "Main".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            dpi: 96,
            area: [0, 0, 1920, 1080],
            frame: [100, 100, 480, 320],
        }
    }

    #[test]
    fn approvals_are_explicit_and_never_cover_disabled_changed_or_forgotten_rules() {
        let layout = sample();
        let key = &layout.key;
        let mut scope = Scope::default();
        scope.refresh(false, 1);
        assert_eq!(scope.start(key, &[]), None);
        scope.approved = true;
        scope.refresh(false, 10);
        assert_eq!(scope.start(key, &[]), Some(10));
        assert!(scope.observing());
        let mut rule = Rule::approved(&layout, layout.rect());
        rule.enabled = false;
        assert_eq!(scope.start(key, &[rule.clone()]), None);
        rule.enabled = true;
        rule.name = "a different program".into();
        assert_eq!(scope.start(key, &[rule]), None);
        scope.refresh(true, 20);
        assert_eq!(scope.start(key, &[]), None);
        scope.remove(key);
        scope.refresh(false, 30);
        assert_eq!(scope.start(key, &[]), None);
        assert_eq!(scope.start("other", &[]), Some(30));
        scope.approved = false;
        scope.refresh(false, 40);
        assert_eq!(scope.start("other", &[]), None);
    }

    #[test]
    fn small_work_area() {
        let t = Layout {
            frame: [352, 182, 320, 240],
            area: [0, 0, 1024, 720],
            ..sample()
        };
        let next = proposal(&t).unwrap();
        assert!(next.width > 320 && next.height > 240);
    }

    #[test]
    fn ordinary_small_windows_can_grow_once_and_large_changes_wait() {
        let t = sample();
        let next = proposal(&t).unwrap();
        assert!(next.width > t.frame[2] && next.height > t.frame[3]);
        let after = Layout {
            frame: coords(next),
            ..t
        };
        assert_eq!(proposal(&after), Ok(next));
        let rect = |width, height| Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        assert!(moderate(rect(1000, 800), rect(850, 760)));
        assert!(!moderate(rect(1000, 800), rect(799, 800)));
        assert!(!moderate(rect(1000, 800), rect(800, 640)));
        assert!(!moderate(rect(100, 200), rect(301, 200)));
    }
}
