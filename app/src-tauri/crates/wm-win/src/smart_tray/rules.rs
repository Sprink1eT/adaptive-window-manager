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
    use std::{
        fs,
        io::{ErrorKind, Write},
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    let file_name = path
        .file_name()
        .ok_or(ErrorKind::InvalidInput)?
        .to_string_lossy();
    let (temp, mut file) = {
        let mut attempt = 0;
        loop {
            let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let candidate =
                path.with_file_name(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
            match fs::File::create_new(&candidate) {
                Ok(file) => break (candidate, file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 8 => {
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    };
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = result.and_then(|_| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
