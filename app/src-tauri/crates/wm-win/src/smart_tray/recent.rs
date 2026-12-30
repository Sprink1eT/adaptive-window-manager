//! 面板只保留一条自动处理结果。消息队列持有弱引用，不能在清空后重放旧的应用或尺寸。
use crate::tray_session::{AutomaticOutcome, Publisher, Summary};
use std::sync::{Arc, Weak};
use wm_core::frame_geometry::Rect;

#[derive(Default)]
pub struct Recent(Option<Arc<Opening>>);

pub struct Opening {
    app: String,
    result: String,
    comparison: String,
    summary: Arc<Summary>,
}

impl Publisher {
    // 在工作线程中同步提取匿名摘要，不把原生面板的应用和尺寸带进读取端。
    pub(super) fn capture_opening(&self, opening: &Weak<Opening>) {
        self.capture(opening.upgrade().as_ref().map(|item| &item.summary));
        self.invalidate_state();
    }
}

// 只冻结这笔自动调整的身份。菜单不延长记录的寿命，也不持有窗口句柄或目标尺寸。
#[derive(Debug)]
pub struct UndoTicket(Weak<Opening>);

impl UndoTicket {
    #[cfg(windows)]
    pub(super) fn for_request(&self, request: &crate::tray_session::control::Request) -> bool {
        self.0
            .upgrade()
            .is_some_and(|entry| request.matches_undo(&entry.summary))
    }

    pub(super) fn matches(&self, receipt: &Weak<Opening>) -> bool {
        Weak::ptr_eq(&self.0, receipt)
    }
}

impl PartialEq for UndoTicket {
    fn eq(&self, other: &Self) -> bool {
        self.matches(&other.0)
    }
}

impl Eq for UndoTicket {}

impl Recent {
    pub(super) fn undo_ticket(&self) -> Option<UndoTicket> {
        let current = self.0.as_ref()?;
        (!current.app.is_empty() && current.summary.allows_recheck())
            .then(|| UndoTicket(Arc::downgrade(current)))
    }

    pub fn replace(
        &mut self,
        outcome: AutomaticOutcome,
        result: String,
        details: Option<(&str, String)>,
    ) -> Weak<Opening> {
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
            summary: Arc::new(Summary::new(outcome)),
        });
        let event = Arc::downgrade(&record);
        self.0 = Some(record);
        event
    }

    // 同一程序可以同时开几扇窗，甚至先后对同一扇窗做试调。只认这笔写入的回执。
    pub fn restored(&mut self, receipt: &Weak<Opening>, frame: Rect) -> Option<Weak<Opening>> {
        let current = self.0.as_ref()?;
        if !Weak::ptr_eq(&Arc::downgrade(current), receipt) {
            return None;
        }
        // 部分调整或待核对的结果没有附带应用信息，恢复后也不能补显。
        if current.app.is_empty() {
            return Some(self.replace(
                AutomaticOutcome::Restored,
                "已撤销自动调整，恢复到原样。".into(),
                None,
            ));
        }
        let name = current.app.clone();
        Some(self.replace(
            AutomaticOutcome::Restored,
            format!(
                "已撤销自动调整  ·  恢复为 {} × {}",
                frame.width, frame.height
            ),
            Some((
                &name,
                "已恢复打开时的位置和大小。后续新窗口仍按当前设置判断。".into(),
            )),
        ))
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

impl Opening {
    // 只收回这一笔摘要的提示，不删除撤销快照，也不影响下一扇窗。
    pub(super) fn withdraw_hint(receipt: &Weak<Opening>) -> bool {
        receipt
            .upgrade()
            .is_some_and(|opening| opening.summary.withdraw_hint())
    }

    // 位置以可见框的左上角为准。只说明已核实的变化，不推断窗口里能看见什么。
    pub fn change(before: Rect, after: Rect) -> String {
        let axis = |a: i32, b: i32, minus, plus| {
            format!(
                "{} {} 像素",
                if b < a { minus } else { plus },
                b.abs_diff(a)
            )
        };
        let movement = match (before.x != after.x, before.y != after.y) {
            (false, false) => "左上角不变".to_owned(),
            (x, y) => {
                let mut moves = Vec::new();
                if x {
                    moves.push(axis(before.x, after.x, "左移", "右移"));
                }
                if y {
                    moves.push(axis(before.y, after.y, "上移", "下移"));
                }
                format!("左上角{}", moves.join("、"))
            }
        };
        let basis = if after.width < before.width || after.height < before.height {
            "缩小前已核对应用下限"
        } else if after.width > before.width || after.height > before.height {
            "给窗口留出更多显示空间"
        } else {
            "只调整位置"
        };
        format!("{basis}，{movement}。\r\n如需恢复，切回这扇窗，使用「撤销本窗」快捷键。")
    }
}

pub(crate) use crate::tray_session::Mode;

impl Mode {
    pub fn lines(self, current: Option<&Opening>) -> [&str; 3] {
        if let Some(r) = current {
            return [&r.app, &r.result, &r.comparison];
        }
        let (state, hint) = match self {
            Self::Global => (
                "已开启，正在等待新窗口",
                "窗口本来就合适、你已开始操作或把握不足时，适窗会保持原样。",
            ),
            Self::Listed => (
                "正在等待已授权应用的新窗口",
                "只处理列表中已启用的应用。已打开的窗口保持原样。",
            ),
            Self::Paused => (
                "自动适配已暂停",
                "恢复前不会自动调整新窗口。仍可手动试调或撤销。",
            ),
            Self::Disabled => (
                "列表中的应用均已停用",
                "在应用管理中启用所选应用，即可恢复对它的自动适配。",
            ),
            Self::Manual => ("尚未开启自动适配", "可以先试调当前窗口，或开启智能适配。"),
        };
        ["", state, hint]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymous_result_is_bound_to_the_latest_receipt_and_its_session() {
        use crate::tray_session::RecentAutomatic::{Empty, Unavailable};
        use crate::tray_session::{channel, AutomaticOutcome::*, UnchangedReason::*};
        let (tx, rx) = std::sync::mpsc::channel();
        let (reader, publisher) = channel(move || tx.send(()).unwrap());
        assert_eq!(reader.recent_automatic(), Unavailable);
        let (other, observer) = channel(|| {});
        let read = || {
            reader
                .last_automatic()
                .map(|r| (r.outcome, r.recheck_original))
        };
        let record = |recent: &mut Recent, kind| {
            // 相同文案和应用无法分辨窗口或写入结果。
            let item = recent.replace(
                kind,
                "已调整".into(),
                Some(("same.exe", "800 × 600".into())),
            );
            publisher.capture_opening(&item);
            item
        };
        let mut recent = Recent::default();
        publisher.publish(Some(Mode::Global), true);
        observer.publish(Some(Mode::Global), true);
        assert_eq!(read(), None);
        assert_eq!(reader.recent_automatic(), Empty);
        rx.try_recv().unwrap();
        let first = record(&mut recent, Adjusted);
        rx.try_recv().unwrap();
        assert_eq!(other.last_automatic(), None);
        let held = first.upgrade().unwrap();
        let current = record(&mut recent, Adjusted);
        Opening::withdraw_hint(&first);
        assert_eq!(read(), Some((Adjusted, true)));
        drop(held);
        assert!(Opening::withdraw_hint(&current));
        assert!(!Opening::withdraw_hint(&current));
        assert_eq!(read(), Some((Adjusted, false)));
        let frame = Rect {
            x: 3,
            y: 2,
            width: 640,
            height: 550,
        };
        publisher.capture_opening(&recent.restored(&current, frame).unwrap());
        assert_eq!(read(), Some((Restored, false)));
        publisher.publish(Some(Mode::Global), true);
        assert_eq!(read(), None);
        // 同一模式、同一文案，仅原因改变也要更新并使首页旧读取失效。
        while rx.try_recv().is_ok() {}
        for reason in [Some(SameFrame), Some(BelowMinimum), None] {
            record(&mut recent, Unchanged(reason));
            rx.try_recv().unwrap();
            assert_eq!(read(), Some((Unchanged(reason), false)));
        }
        recent.clear();
        assert_eq!(read(), None);
        record(&mut recent, Unconfirmed);
        assert_eq!(read(), Some((Unconfirmed, false)));
        drop(publisher);
        assert_eq!(reader.recent_automatic(), Unavailable);
        assert_eq!(read(), None);
    }

    #[test]
    fn only_a_successful_adjustment_with_a_readback_counts() {
        use AutomaticOutcome::*;
        let outcome = AutomaticOutcome::evaluated;
        use crate::tray_session::UnchangedReason::*;
        for reason in [None, Some(SameFrame), Some(BelowMinimum)] {
            assert_eq!(outcome(true, None, reason), Unchanged(reason));
            assert_eq!(outcome(true, Some(true), reason), Adjusted);
            assert_eq!(outcome(true, Some(false), reason), Unconfirmed);
            for stored in [None, Some(false), Some(true)] {
                assert_eq!(outcome(false, stored, reason), Unconfirmed);
            }
        }
    }

    #[test]
    fn restoring_is_bound_to_one_receipt_even_with_identical_results() {
        let mut recent = Recent::default();
        let mut opening = || {
            recent.replace(
                AutomaticOutcome::Adjusted,
                "已调整".into(),
                Some(("same.exe", "撤销本窗".into())),
            )
        };
        let first = opening();
        let held = first.upgrade().unwrap();
        let second = opening();
        let frame = Rect {
            x: -360,
            y: 10,
            width: 300,
            height: 430,
        };
        assert!(recent.restored(&first, frame).is_none());
        assert!(recent.restored(&Weak::new(), frame).is_none());
        let changed = recent.restored(&second, frame).unwrap();
        assert!(second.upgrade().is_none());
        let restored = changed.upgrade().unwrap();
        let [name, result, note] = Mode::Global.lines(Some(&restored));
        assert_eq!(name, "same.exe");
        assert!(result.contains("已撤销") && result.contains("300 × 430"));
        assert!(!note.contains("撤销本窗"));
        recent.clear();
        assert!(recent.restored(&changed, frame).is_none());
        drop(held);

        let pending = recent.replace(AutomaticOutcome::Unconfirmed, "待核对".into(), None);
        let undone = recent.restored(&pending, frame).unwrap();
        assert_eq!(
            Mode::Global.lines(undone.upgrade().as_deref()),
            ["", "已撤销自动调整，恢复到原样。", ""]
        );
    }

    #[test]
    fn visible_motion_distinguishes_translation_from_resize() {
        let start = Rect {
            x: -300,
            y: 5,
            width: 240,
            height: 320,
        };
        let note = |end| Opening::change(start, end);
        assert!(note(Rect {
            x: -320,
            y: 80,
            ..start
        })
        .contains("只调整位置，左上角左移 20 像素、下移 75 像素"));
        assert!(note(Rect {
            width: 580,
            ..start
        })
        .contains("更多显示空间，左上角不变"));
        assert!(note(Rect {
            x: 5,
            width: 180,
            height: 480,
            ..start
        })
        .contains("已核对应用下限，左上角右移 305 像素"));
    }

    #[test]
    fn only_the_latest_verified_opening_can_show_an_app_and_dimensions() {
        let mut recent = Recent::default();
        let first = recent.replace(
            AutomaticOutcome::Adjusted,
            "已调整".into(),
            Some(("a.exe", "起始 800 × 640".into())),
        );
        let skipped = recent.replace(
            AutomaticOutcome::Unchanged(None),
            "低于应用下限，未调整".into(),
            Some((
                &"很长的名字".repeat(40),
                "原建议 710 × 540（授权范围内）".into(),
            )),
        );
        assert!(first.upgrade().is_none());
        {
            let current = skipped.upgrade();
            let [name, outcome, comparison] = Mode::Global.lines(current.as_deref());
            assert!(name.ends_with('…') && name.chars().count() == 25);
            assert_eq!(outcome, "低于应用下限，未调整");
            assert!(comparison.contains("710 × 540"));
        }
        let unknown = recent.replace(
            AutomaticOutcome::Unconfirmed,
            "无法核实最终位置".into(),
            None,
        );
        assert!(skipped.upgrade().is_none());
        assert_eq!(
            Mode::Global.lines(unknown.upgrade().as_deref()),
            ["", "无法核实最终位置", ""]
        );
        recent.clear();
        assert!(unknown.upgrade().is_none());
        assert_eq!(Mode::Global.lines(None)[1], "已开启，正在等待新窗口");
    }

    #[test]
    fn scope_reports_waiting_only_for_enabled_new_windows() {
        use Mode::*;
        let mut recent = Recent::default();
        let result = recent.replace(
            AutomaticOutcome::Adjusted,
            "已调整".into(),
            Some(("a.exe", "可撤销本窗".into())),
        );
        for (active, all, enabled, empty, mode, expected) in [
            (true, false, false, true, Manual, "尚未开启"),
            (true, true, false, true, Global, "已开启"),
            (true, true, true, false, Global, "已开启"),
            (true, false, true, false, Listed, "正在等待已授权"),
            (false, true, false, true, Paused, "自动适配已暂停"),
            (false, false, true, false, Paused, "自动适配已暂停"),
            (true, false, false, false, Disabled, "列表中的应用均已停用"),
        ] {
            let detected = Mode::from_state(active, all, enabled, empty);
            assert_eq!(detected, mode);
            let [_, title, hint] = detected.lines(None);
            assert!(title.starts_with(expected));
            assert!(title.chars().count() <= 28 && hint.chars().count() <= 38);
            assert_eq!(
                detected.lines(result.upgrade().as_deref()),
                ["a.exe", "已调整", "可撤销本窗"]
            );
        }
    }
}
