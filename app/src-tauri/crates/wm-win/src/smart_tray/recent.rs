//! 面板只保留一条自动处理结果。消息队列持有弱引用，不能在清空后重放旧的应用或尺寸。
use std::sync::{Arc, Weak};

#[derive(Default)]
pub struct Recent(Option<Arc<Opening>>);

pub struct Opening {
    app: String,
    result: String,
    comparison: String,
}

impl Recent {
    pub fn replace(&mut self, result: String, details: Option<(&str, String)>) -> Weak<Opening> {
        // 只显示已核实的程序名。它单独占一行，名字再长也不能挤掉操作结果。
        let (app, comparison) = details
            .map(|(name, note)| {
                let mut chars = name.chars();
                let mut short: String = chars.by_ref().take(24).collect();
                if chars.next().is_some() {
                    short.push('…');
                }
                (short, note)
            })
            .unwrap_or_default();
        let record = Arc::new(Opening {
            app,
            result,
            comparison,
        });
        let event = Arc::downgrade(&record);
        self.0 = Some(record);
        event
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

impl Opening {
    pub fn lines(current: Option<&Self>) -> [&str; 3] {
        match current {
            Some(r) => [&r.app, &r.result, &r.comparison],
            None => [
                "",
                "尚无自动开窗结果",
                "仅自动处理已添加应用。试调可用于其他普通窗口。退出后清空撤销。",
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_verified_opening_can_show_an_app_and_dimensions() {
        let mut recent = Recent::default();
        let first = recent.replace("已调整".into(), Some(("a.exe", "起始 800 × 640".into())));
        let skipped = recent.replace(
            "低于应用下限，未调整".into(),
            Some((
                &"很长的名字".repeat(40),
                "原建议 710 × 540（授权范围内）".into(),
            )),
        );
        assert!(first.upgrade().is_none());
        {
            let current = skipped.upgrade();
            let [name, outcome, comparison] = Opening::lines(current.as_deref());
            assert!(name.ends_with('…') && name.chars().count() == 25);
            assert_eq!(outcome, "低于应用下限，未调整");
            assert!(comparison.contains("710 × 540"));
        }
        let unknown = recent.replace("无法核实最终位置".into(), None);
        assert!(skipped.upgrade().is_none());
        assert_eq!(
            Opening::lines(unknown.upgrade().as_deref()),
            ["", "无法核实最终位置", ""]
        );
        recent.clear();
        assert!(unknown.upgrade().is_none());
        assert_eq!(&Opening::lines(None)[..2], ["", "尚无自动开窗结果"]);
    }
}
