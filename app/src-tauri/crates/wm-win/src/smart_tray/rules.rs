//! 选择应用只授权判断。新窗口每次重新评估，持久化记录不能用作写窗目标。
use serde::{Deserialize, Serialize};
use std::path::Path;
use wm_core::{
    auto_fit_policy::{FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS, FIRST_PLACEMENT_MAX_WAIT_MS},
    frame_geometry::Rect,
    layout::window_comfort::{
        evaluate_window_comfort, evaluate_window_trial, ComfortError, ComfortInput, ComfortResult,
        DecisionKind, DisplayConstraints, EvidenceSufficiency,
    },
    window_write::{classify_readback, ReadbackVerdict},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub key: String,
    pub name: String,
    pub class: String,
    pub monitor: String,
    pub dpi: i32,
    pub area: [i32; 4],
    pub frame: [i32; 4],
}

pub fn coords(r: Rect) -> [i32; 4] {
    [r.x, r.y, r.width, r.height]
}

impl Layout {
    pub fn rect(&self) -> Rect {
        let [x, y, width, height] = self.frame;
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn valid(&self) -> bool {
        let [x, y, w, h] = self.area;
        let r = self.rect();
        valid_app(&self.key, &self.name, &self.class)
            && token(&self.monitor, "mon_", 16)
            && (48..=768).contains(&self.dpi)
            && w > 0
            && h > 0
            && r.width > 0
            && r.height > 0
            && r.x >= x
            && r.y >= y
            && i64::from(r.x) + i64::from(r.width) <= i64::from(x) + i64::from(w)
            && i64::from(r.y) + i64::from(r.height) <= i64::from(y) + i64::from(h)
    }

    pub fn same_context(&self, other: &Self) -> bool {
        self.key == other.key
            && self.name == other.name
            && self.class == other.class
            && self.monitor == other.monitor
            && self.area == other.area
            && self.dpi == other.dpi
    }
}

fn token(s: &str, prefix: &str, n: usize) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|v| v.len() == n && v.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn valid_app(key: &str, name: &str, class: &str) -> bool {
    let clean = |s: &str| {
        !s.is_empty()
            && s.len() <= 1024
            && !s.chars().any(|c| c.is_control() || c == '/' || c == '\\')
    };
    token(key, "app_", 32) && clean(name) && clean(class)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub key: String,
    pub name: String,
    class: String,
    pub enabled: bool,
    // 只批准明确展示过的推荐宽高和对应显示条件。没有保存 x / y。
    pub size: [i32; 2],
    monitor: String,
    area: [i32; 4],
    dpi: i32,
}

impl Rule {
    pub fn approved(t: &Layout, goal: Rect) -> Self {
        Self {
            key: t.key.clone(),
            name: t.name.clone(),
            class: t.class.clone(),
            enabled: true,
            size: [goal.width, goal.height],
            monitor: t.monitor.clone(),
            area: t.area,
            dpi: t.dpi,
        }
    }
    fn valid(&self) -> bool {
        valid_app(&self.key, &self.name, &self.class)
            && token(&self.monitor, "mon_", 16)
            && (48..=768).contains(&self.dpi)
            && (1..=self.area[2]).contains(&self.size[0])
            && (1..=self.area[3]).contains(&self.size[1])
    }
    pub fn matches(&self, t: &Layout) -> bool {
        // 保留读取、移除旧记录的能力，不能让一条宿主记录使整份应用名单失效。
        self.enabled
            && self.key == t.key
            && self.name == t.name
            && self.class == t.class
            && !crate::is_shared_app_host(&t.name)
    }
    pub fn same_display(&self, t: &Layout) -> bool {
        self.area == t.area && self.dpi == t.dpi && self.monitor == t.monitor
    }

    // 本次试调授权无“只移位置”的豁免，重算后的结果也必须逐轴完全相等。
    pub fn accepts_trial(&self, t: &Layout, goal: Rect) -> bool {
        self.matches(t) && self.same_display(t) && self.size == [goal.width, goal.height]
    }

    pub fn allows(&self, t: &Layout, goal: Rect) -> bool {
        self.matches(t)
            && ((goal.width, goal.height) == (t.frame[2], t.frame[3])
                || (self.same_display(t) && self.size == [goal.width, goal.height]))
    }

    // 现行判断结束后才对照同一份开窗外框。只返回面板文字，不提供可执行的目标。
    pub fn comparison(&self, t: &Layout, goal: Rect) -> Option<String> {
        if !self.matches(t) || !t.valid() {
            return None;
        }
        let [_, _, w, h] = t.frame;
        let resize = |r: Rect| (r.width, r.height) != (w, h);
        let describe = |r: Rect| {
            if r == t.rect() {
                return "保持原样".to_owned();
            }
            if !resize(r) {
                return "仅移动".to_owned();
            }
            let scope = if self.allows(t, r) {
                "授权范围内"
            } else {
                "超出授权"
            };
            format!("{} × {}（{scope}）", r.width, r.height)
        };
        // 少改宽高只会细化改尺寸的建议，保持和仅挪位置不必再算。
        let trial = if resize(goal) {
            suggest_trial(t, true).ok()?
        } else {
            goal
        };
        let alternative = if trial == goal {
            "与原建议一致".into()
        } else {
            format!(" {}", describe(trial))
        };
        Some(format!(
            "尺寸参考    起始 {w} × {h}    原建议 {}\r\n少改宽高{alternative}   ·   仅对照，不执行",
            describe(goal)
        ))
    }

    // 只解释已匹配但未获准改大小的建议。换屏或缩放也会连带改变工作区，先说主要原因。
    pub fn skipped_resize_note(&self, t: &Layout, goal: Rect) -> String {
        let reason = if self.monitor != t.monitor {
            "显示器与授权时不同".to_owned()
        } else if self.dpi != t.dpi {
            "屏幕缩放与授权时不同".to_owned()
        } else if self.area != t.area {
            "工作区与授权时不同".to_owned()
        } else {
            let [w, h] = self.size;
            format!("与已认可的 {w} × {h} 不同")
        };
        format!("未调整  ·  建议 {} × {}，{reason}", goal.width, goal.height)
    }
}

fn rect([x, y, width, height]: [i32; 4]) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// 纯视觉建议没有应用内容证据。授权只能决定可否执行，不能替代计算或改变评分。
pub fn suggest(layout: &Layout) -> Result<Rect, &'static str> {
    suggest_with(layout, evaluate_window_comfort)
}

/// 原授权继续使用原建议，只有明确认可的试调方案才将少改结果用于自动判断。
pub fn suggest_trial(layout: &Layout, less_resize: bool) -> Result<Rect, &'static str> {
    if less_resize {
        suggest_with(layout, evaluate_window_trial)
    } else {
        suggest(layout)
    }
}

fn suggest_with(
    layout: &Layout,
    evaluate: fn(&ComfortInput) -> Result<ComfortResult, ComfortError>,
) -> Result<Rect, &'static str> {
    let error = "无法核实这扇窗的建议，保留原样。";
    if !layout.valid() {
        return Err(error);
    }
    let current = layout.rect();
    let result = evaluate(&ComfortInput {
        work_area: rect(layout.area),
        current_frame: current,
        dpi: layout.dpi as u32,
        app_min_size: None,
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    })
    .map_err(|_| error)?;
    let goal = result.recommended_frame;
    if result.evidence != EvidenceSufficiency::InsufficientVisualOnly
        || !matches!(
            result.decision,
            DecisionKind::KeepOriginal
                | DecisionKind::AdjustPositionOnly
                | DecisionKind::VisualSuggestionOnly
        )
        || !(Layout {
            frame: coords(goal),
            ..layout.clone()
        })
        .valid()
    {
        return Err(error);
    }
    Ok(
        if result.decision == DecisionKind::KeepOriginal || !changed(current, goal) {
            current
        } else {
            goal
        },
    )
}

pub fn changed(before: Rect, after: Rect) -> bool {
    classify_readback(before, after) == ReadbackVerdict::BeyondTolerance
}

// 启用与恢复不追补旧事件。发现延迟和等待分开计，排队不能刷新期限。
pub fn fresh(enabled_at: u64, appeared: u64, observed: u64, now: u64) -> bool {
    appeared > enabled_at
        && observed >= appeared
        && now >= observed
        && observed - appeared <= FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS
        && now - observed <= FIRST_PLACEMENT_MAX_WAIT_MS
}

pub fn load(path: &Path) -> Result<Vec<Rule>, &'static str> {
    let error = "读取本地应用列表失败。本次未开启自动调整。";
    if !path.try_exists().map_err(|_| error)? {
        return Ok(Vec::new());
    }
    if path.metadata().map_err(|_| error)?.len() > 1024 * 1024 {
        return Err(error);
    }
    let layouts: Vec<Rule> =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| error)?).map_err(|_| error)?;
    if layouts.len() > 128
        || layouts
            .iter()
            .enumerate()
            .any(|(i, r)| !r.valid() || layouts[..i].iter().any(|l| l.key == r.key))
    {
        return Err(error);
    }
    Ok(layouts)
}

pub fn save(path: &Path, layouts: &[Rule]) -> Result<(), &'static str> {
    let error = "没有写入应用列表，请检查本机存储空间及权限。";
    if layouts.len() > 128 {
        return Err("已添加 128 个应用，请先移除不用的记录。");
    }
    let bytes = serde_json::to_vec(layouts).map_err(|_| error)?;
    save_file(path, &bytes).map_err(|_| error)
}

pub fn save_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    save_file_if(path, bytes, || true).map(|_| ())
}

pub(super) fn save_file_if(
    path: &Path,
    bytes: &[u8],
    valid: impl FnOnce() -> bool,
) -> std::io::Result<bool> {
    use std::{fs, io::Write};
    fs::create_dir_all(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    // 提交前最后核对文档、授权和代次。等待刷盘时撤销的请求不能扩大权限。
    let saved = result.and_then(|_| {
        if !valid() {
            return Ok(false);
        }
        fs::rename(&temp, path).map(|_| true)
    });
    if !matches!(saved, Ok(true)) {
        let _ = fs::remove_file(&temp);
    }
    saved
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "daily.exe".into(),
            class: "MainWindow".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            area: [-1920, 0, 1920, 1040],
            frame: [-1650, 60, 1120, 840],
            dpi: 120,
        }
    }

    #[test]
    fn existing_shared_host_rule_is_readable_but_never_grants_permission() {
        for name in ["ApplicationFrameHost.exe", "wwahost.exe"] {
            let t = Layout {
                name: name.into(),
                ..sample()
            };
            let rule = Rule::approved(&t, t.rect());
            assert!(rule.valid());
            assert!(!rule.matches(&t));
            assert!(!rule.allows(&t, t.rect()));
        }
    }

    #[test]
    fn preserve_width_only_changes_opted_in_trial_and_comparison() {
        let mut t = Layout {
            dpi: 96,
            area: [0, 0, 1200, 1872],
            frame: [50, 136, 1100, 1600],
            ..sample()
        };
        let original = rect([270, 228, 660, 1272]);
        let trial = rect([50, 228, 1100, 1272]);
        assert_eq!(suggest(&t), Ok(original));
        assert_eq!(suggest_trial(&t, false), Ok(original));
        assert_eq!(suggest_trial(&t, true), Ok(trial));
        let rule = Rule::approved(&t, original);
        let note = rule.comparison(&t, original).unwrap();
        assert!(note.contains("少改宽高 1100 × 1272（超出授权）"));
        assert!(rule.allows(&t, original) && !rule.allows(&t, trial));

        // 贴边仍在工作区内。越界一像素则不再提供试调或对照。
        t.frame[1] = 0;
        assert_eq!(suggest_trial(&t, true), Ok(trial));
        t.frame[1] = -1;
        assert!(suggest(&t).is_err());
        assert!(suggest_trial(&t, false).is_err());
        assert!(suggest_trial(&t, true).is_err());
        assert_eq!(rule.comparison(&t, original), None);
    }

    #[test]
    fn only_explicit_trials_reduce_size_changes_on_adjacent_openings() {
        // #401 的两扇窗只差 1 px。若自动判断也改用试调建议，旧授权会只命中第一扇。
        let mut t = Layout {
            dpi: 96,
            area: [0, 0, 1920, 1040],
            frame: [747, 28, 525, 878],
            ..sample()
        };
        let old = rect([346, 95, 1228, 790]);
        let trial = rect([529, 61, 862, 878]);
        let rule = Rule::approved(&t, trial);
        for (height, expected) in [(878, trial), (879, rect([529, 61, 861, 879]))] {
            t.frame[3] = height;
            assert_eq!(suggest_trial(&t, true), Ok(expected));
            assert_eq!(suggest_trial(&t, false), Ok(old));
            assert_eq!(suggest(&t), Ok(old));
            assert!(!rule.allows(&t, old));
            assert_eq!(rule.allows(&t, expected), height == 878);
        }
        t.frame = coords(trial);
        assert_eq!(suggest_trial(&t, true), Ok(trial));
        t.frame = [3, 3, trial.width, trial.height];
        let moved = suggest_trial(&t, true).unwrap();
        assert_ne!(moved, t.rect());
        assert_eq!(suggest(&t), Ok(moved));
        assert_eq!([moved.width, moved.height], rule.size);
    }

    #[test]
    fn comparison_checks_each_suggestion_against_the_original_permission() {
        let mut t = Layout {
            dpi: 96,
            area: [0, 0, 1920, 1040],
            frame: [747, 28, 525, 878],
            ..sample()
        };
        let original = suggest(&t).unwrap();
        let trial = suggest_trial(&t, true).unwrap();
        for (approved, first, second) in [
            (original, "授权范围内", "超出授权"),
            (trial, "超出授权", "授权范围内"),
        ] {
            let mut rule = Rule::approved(&t, approved);
            let note = rule.comparison(&t, original).unwrap();
            let (a, b) = note.split_once("\r\n").unwrap();
            assert!(a.contains("525 × 878"));
            assert!(a.contains(&format!("原建议 1228 × 790（{first}）")));
            assert!(b.contains(&format!("少改宽高 862 × 878（{second}）")));
            assert!(b.contains("仅对照，不执行"));
            assert!(!note.contains(&t.name) && !note.contains(&t.class) && !note.contains(&t.key));
            rule.enabled = false;
            assert_eq!(rule.comparison(&t, original), None);
        }
        let rule = Rule::approved(&t, original);
        t.frame[3] += 1;
        assert!(rule.comparison(&t, original).unwrap().contains("861 × 879"));
        t.class = "OtherWindow".into();
        assert_eq!(rule.comparison(&t, original), None);
    }

    #[test]
    fn comparison_explains_equal_suggestions() {
        let mut t = Layout {
            dpi: 96,
            area: [0, 0, 1440, 840],
            frame: [7, 73, 430, 748],
            ..sample()
        };
        let goal = suggest(&t).unwrap();
        let rule = Rule::approved(&t, goal);
        assert_ne!(t.frame[2], goal.width);
        let note = |t: &Layout| rule.comparison(t, suggest(t).unwrap()).unwrap();
        assert!(note(&t).contains("与原建议一致"));
        t.frame = coords(goal);
        assert!(note(&t).contains("保持原样"));
        t.frame = [3, 3, goal.width, goal.height];
        assert!(note(&t).contains("仅移动"));
    }

    #[test]
    fn algorithm_decides_again_for_each_opening() {
        let small = Layout {
            frame: [-1860, 55, 360, 300],
            ..sample()
        };
        let goal = suggest(&small).unwrap();
        assert!(goal.width > 360);
        let rule = Rule::approved(&small, goal);
        assert!(rule.allows(&small, goal));
        let kept = Layout {
            frame: coords(goal),
            ..small.clone()
        };
        assert_eq!(suggest(&kept), Ok(goal));
        let corner = Layout {
            frame: [-1917, 3, goal.width, goal.height],
            ..small.clone()
        };
        let moved = suggest(&corner).unwrap();
        assert_ne!(moved, goal);
        assert_ne!(moved, corner.rect());
        assert_eq!((moved.width, moved.height), (goal.width, goal.height));
        assert!(rule.allows(&corner, moved));

        let other = Layout {
            area: [0, 0, 2560, 1400],
            frame: [30, 60, 360, 300],
            ..small.clone()
        };
        assert!(!small.same_context(&other));
        let fresh = suggest(&other).unwrap();
        assert_ne!(fresh.width, goal.width);
        assert!(!rule.allows(&other, fresh));
        assert!(!rule.allows(
            &Layout {
                dpi: 144,
                ..small.clone()
            },
            goal
        ));
        assert!(!rule.matches(&Layout {
            class: "Dialog".into(),
            ..small.clone()
        }));
        assert!(!rule.matches(&Layout {
            key: format!("app_{}", "2".repeat(32)),
            ..small.clone()
        }));
        assert!(!Rule {
            enabled: false,
            ..rule
        }
        .matches(&small));
    }

    #[test]
    fn skipped_resize_compares_the_suggestion_with_the_approved_size() {
        // #392 的 224w 案例，固定当时两次建议，只检查状态说明，不锁定算法的打分。
        let t = Layout {
            area: [-1160, 80, 1160, 702],
            frame: [-1099, 279, 810, 356],
            dpi: 96,
            name: "很长的名字".repeat(40),
            ..sample()
        };
        let approved = rect([-951, 144, 742, 533]);
        let goal = rect([-998, 128, 835, 575]);
        let rule = Rule::approved(&t, approved);
        assert!(rule.matches(&t) && rule.allows(&t, approved) && !rule.allows(&t, goal));
        let note = rule.skipped_resize_note(&t, goal);
        assert!(note.contains("建议 835 × 575") && note.contains("已认可的 742 × 533"));
        assert!(!note.contains(&t.name));
        assert!(!note.contains("-1099") && !note.contains(&t.key));
        assert!(note.starts_with("未调整") && !note.contains('\n'));
    }

    #[test]
    fn skipped_resize_names_the_changed_display_condition() {
        let mut t = sample();
        let goal = rect([-1700, 70, 1300, 800]);
        let rule = Rule::approved(&t, goal);
        let moved = Rect {
            x: -1600,
            ..t.rect()
        };
        let check = |layout: &Layout, reason: &str| {
            assert!(rule.matches(layout) && !rule.allows(layout, goal));
            assert!(rule.allows(layout, moved));
            let note = rule.skipped_resize_note(layout, goal);
            assert!(note.contains(reason) && !note.contains(&layout.monitor));
        };
        t.area[3] -= 40;
        check(&t, "工作区");
        t.dpi = 144;
        check(&t, "缩放");
        t.monitor = format!("mon_{}", "1".repeat(16));
        check(&t, "显示器");
    }

    #[test]
    fn delayed_or_previously_open_windows_are_skipped() {
        assert!(fresh(20, 30, 60, 100));
        assert!(!fresh(31, 30, 60, 100));
        assert!(!fresh(20, 30, 60, 400));
        assert!(!fresh(20, 30, 1100, 1150));
    }
    #[test]
    fn replacing_and_removing_rules_changes_only_the_explicit_list() {
        let dir = std::env::temp_dir().join(format!(
            "awm-memory-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("memory.json");
        assert!(load(&path).unwrap().is_empty());
        let rule = Rule::approved(&sample(), suggest(&sample()).unwrap());
        save(&path, std::slice::from_ref(&rule)).unwrap();
        assert!(!save_file_if(&path, b"[]", || false).unwrap());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(load(&path).unwrap(), [rule]);
        save(&path, &[]).unwrap();
        assert!(load(&path).unwrap().is_empty());
        std::fs::write(&path, b"[{}]").unwrap();
        assert!(load(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
