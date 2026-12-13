//! 热键组合的解析、规范化、冲突检测与批量重绑计划（纯逻辑，不碰平台）。
//!
//! 为什么先在这里做成纯数据：旧版把字符串比较、互换键位顺序和回滚纠缠在
//! 活的管理器里，导致规范化误判与回滚路径难以单测。这里所有决定都由
//! 类型化的 `HotkeyCombo` 与纯的计划步骤组成，平台层只按计划执行并报告成败。

use std::collections::{BTreeMap, BTreeSet};

/// Alt 修饰位（与 Win32 `MOD_ALT` 一致）。
pub const MOD_ALT: u8 = 0x01;
/// Ctrl 修饰位（与 Win32 `MOD_CONTROL` 一致）。
pub const MOD_CONTROL: u8 = 0x02;
/// Shift 修饰位（与 Win32 `MOD_SHIFT` 一致）。
pub const MOD_SHIFT: u8 = 0x04;
/// Win 修饰位（与 Win32 `MOD_WIN` 一致）。
pub const MOD_WIN: u8 = 0x08;
/// 注册时默认附带的“不重复”标志；永不存入组合本身，见 [`HotkeyCombo::register_modifiers`]。
pub const MOD_NOREPEAT: u16 = 0x4000;

/// 已知修饰位掩码，构造器以此拒绝未知位，保证不变量 1。
const KNOWN_MODIFIERS: u8 = MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN;

mod tables;

use tables::{NAMED_VK, SAFE_PUNCT_LABELS, VK_LABELS};

/// 解析错误。调用方靠变体区分“格式错”与“不适合持久化”，不再用空值混吞。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyError {
    /// 输入为空或全空白。
    Empty,
    /// 拆分后出现空项，如 `Ctrl++F`。
    EmptyToken(String),
    /// 同一修饰出现两次（左右别名折叠后同样算重复）。
    DuplicateModifier(String),
    /// 无法识别的主键令牌。
    UnsupportedKey(String),
    /// 出现两个以上主键。
    MultiplePrimaryKeys(String),
    /// 只有修饰键、没有主键。
    MissingPrimaryKey(String),
    /// 没有任何修饰键且未放宽（对应旧版默认行为）。
    MissingModifier(String),
    /// 能解析，但不含 Ctrl/Alt/Win（如仅 Shift），不适合做持久化全局热键。
    NotPersistent(String),
    /// 构造器收到未知修饰位。
    UnknownModifierBits(u8),
    /// 构造器收到无法命名的虚键码。
    UnsupportedVirtualKey(u16),
}

impl std::fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "组合键不能为空"),
            Self::EmptyToken(input) => write!(f, "组合键包含空项: {input:?}"),
            Self::DuplicateModifier(token) => write!(f, "组合键包含重复修饰键 {token:?}"),
            Self::UnsupportedKey(token) => write!(f, "不支持的按键 {token:?}"),
            Self::MultiplePrimaryKeys(input) => write!(f, "组合键只能包含一个主键: {input:?}"),
            Self::MissingPrimaryKey(input) => write!(f, "组合键缺少主键: {input:?}"),
            Self::MissingModifier(input) => {
                write!(f, "全局组合键必须至少包含一个修饰键: {input:?}")
            }
            Self::NotPersistent(input) => {
                write!(f, "持久化组合键必须包含 Ctrl、Alt 或 Win 之一: {input:?}")
            }
            Self::UnknownModifierBits(bits) => write!(f, "未知修饰位: {bits:#x}"),
            Self::UnsupportedVirtualKey(vk) => write!(f, "不支持的虚拟键码: {vk:#x}"),
        }
    }
}

impl std::error::Error for HotkeyError {}

/// 修饰别名 → 通用修饰位。左右侧别名在此折叠：Win32 注册本就无左右之分，
/// 录制控件若给出带侧别的名称必须与通用写法判为同一组合。
fn modifier_flag(lower: &str) -> Option<u8> {
    Some(match lower {
        "ctrl" | "control" | "lctrl" | "rctrl" | "lcontrol" | "rcontrol" => MOD_CONTROL,
        "alt" | "lalt" | "ralt" | "lmenu" | "rmenu" => MOD_ALT,
        "shift" | "lshift" | "rshift" => MOD_SHIFT,
        "win" | "meta" | "super" | "lwin" | "rwin" | "lmeta" | "rmeta" | "lsuper" | "rsuper" => {
            MOD_WIN
        }
        _ => return None,
    })
}

/// 把单个主键名称解析为虚键码（对应旧版 `parse_primary_key`）。
pub fn parse_primary_key(token: &str) -> Option<u16> {
    let lower = token.to_ascii_lowercase();
    if let Some((_, vk)) = NAMED_VK.iter().find(|(name, _)| *name == lower) {
        return Some(*vk);
    }
    let bytes = token.as_bytes();
    if bytes.len() == 1 {
        let upper = bytes[0].to_ascii_uppercase();
        if upper.is_ascii_alphabetic() || upper.is_ascii_digit() {
            return Some(u16::from(upper));
        }
        return None;
    }
    // 功能键 F1~F24：虚键码自 VK_F1=0x70 连续排列。
    if lower.starts_with('f') && lower[1..].bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(num) = lower[1..].parse::<u16>() {
            if (1..=24).contains(&num) {
                return Some(0x70 + (num - 1));
            }
        }
    }
    None
}

/// 虚键码 → 规范主键标签；无法命名时返回 `None`（构造器据此拒绝）。
pub fn primary_key_label(vk: u16) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        if let Some(ch) = char::from_u32(u32::from(vk)) {
            return Some(ch.to_string());
        }
    }
    if (0x70..=0x87).contains(&vk) {
        return Some(format!("F{}", vk - 0x70 + 1));
    }
    VK_LABELS
        .iter()
        .find(|(code, _)| *code == vk)
        .map(|(_, label)| (*label).to_string())
}

/// 75% 及更小键盘安全的主键标签；范围同旧 `format_combo`。
fn safe_key_label(vk: u16) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        if let Some(ch) = char::from_u32(u32::from(vk)) {
            return Some(ch.to_string());
        }
        return None;
    }
    SAFE_PUNCT_LABELS
        .iter()
        .find(|(code, _)| *code == vk)
        .map(|(_, label)| (*label).to_string())
}

/// 规范化组合键。相等与哈希只看 `(modifiers, vk)`，书写顺序与别名天然归一。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HotkeyCombo {
    modifiers: u8,
    vk: u16,
}

impl HotkeyCombo {
    const fn from_raw(modifiers: u8, vk: u16) -> Self {
        Self { modifiers, vk }
    }

    /// 构造并校验不变量：修饰位必须来自已知集合，虚键码必须可命名。
    pub fn new(modifiers: u8, vk: u16) -> Result<Self, HotkeyError> {
        if modifiers & !KNOWN_MODIFIERS != 0 {
            return Err(HotkeyError::UnknownModifierBits(modifiers));
        }
        if primary_key_label(vk).is_none() {
            return Err(HotkeyError::UnsupportedVirtualKey(vk));
        }
        Ok(Self { modifiers, vk })
    }

    /// 修饰位（不含 `MOD_NOREPEAT`）。
    pub fn modifiers(&self) -> u8 {
        self.modifiers
    }

    /// 主键虚键码。
    pub fn vk(&self) -> u16 {
        self.vk
    }

    /// 是否含有 Ctrl/Alt/Win 之一（旧版持久化热键的门槛，避免仅 Shift 破坏打字）。
    pub fn is_persistent(&self) -> bool {
        self.modifiers & (MOD_CONTROL | MOD_ALT | MOD_WIN) != 0
    }

    /// 主键是否位于 75% 安全区（字母数字与常见标点，不含 F 区/导航区/方向键）。
    pub fn is_compact_75_safe(&self) -> bool {
        safe_key_label(self.vk).is_some()
    }

    /// 平台注册用的修饰值：默认附带 `MOD_NOREPEAT`，按住连续触发时不附。
    pub fn register_modifiers(&self, repeat: bool) -> u16 {
        let base = u16::from(self.modifiers);
        if repeat {
            base
        } else {
            base | MOD_NOREPEAT
        }
    }

    /// 解析配置字符串（必须至少含一个修饰键，对应旧 `parse_hotkey` 默认）。
    pub fn parse(input: &str) -> Result<Self, HotkeyError> {
        Self::parse_inner(input, false)
    }

    /// 解析并允许无修饰单键（对应旧 `allow_no_modifier=True`）。
    pub fn parse_allow_no_modifier(input: &str) -> Result<Self, HotkeyError> {
        Self::parse_inner(input, true)
    }

    /// 解析持久化热键：格式合法且须含 Ctrl/Alt/Win，否则 `NotPersistent`。
    pub fn parse_persistent(input: &str) -> Result<Self, HotkeyError> {
        let combo = Self::parse(input)?;
        if !combo.is_persistent() {
            return Err(HotkeyError::NotPersistent(input.to_string()));
        }
        Ok(combo)
    }

    fn parse_inner(input: &str, allow_no_modifier: bool) -> Result<Self, HotkeyError> {
        if input.trim().is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut modifiers: u8 = 0;
        let mut vk: Option<u16> = None;
        for raw in input.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(HotkeyError::EmptyToken(input.to_string()));
            }
            let lower = token.to_ascii_lowercase();
            if let Some(flag) = modifier_flag(&lower) {
                if modifiers & flag != 0 {
                    return Err(HotkeyError::DuplicateModifier(token.to_string()));
                }
                modifiers |= flag;
                continue;
            }
            let Some(parsed_vk) = parse_primary_key(token) else {
                return Err(HotkeyError::UnsupportedKey(token.to_string()));
            };
            if vk.is_some() {
                return Err(HotkeyError::MultiplePrimaryKeys(input.to_string()));
            }
            vk = Some(parsed_vk);
        }
        // 校验顺序与旧版一致：先报缺修饰，再报缺主键，避免对拍分类漂移。
        if modifiers == 0 && !allow_no_modifier {
            return Err(HotkeyError::MissingModifier(input.to_string()));
        }
        let Some(vk) = vk else {
            return Err(HotkeyError::MissingPrimaryKey(input.to_string()));
        };
        Ok(Self { modifiers, vk })
    }

    /// 全量规范字符串：修饰按 Ctrl、Alt、Shift、Win 定序后接主键标签。
    /// 任意合法组合往返成立（无修饰组合即裸主键名，如 `Esc`）。
    pub fn to_config_string(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers & MOD_CONTROL != 0 {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt".to_string());
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift".to_string());
        }
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win".to_string());
        }
        // 不变量保证标签存在；用空串兜底避免纯逻辑里 panic。
        parts.push(primary_key_label(self.vk).unwrap_or_default());
        parts.join("+")
    }

    /// 复刻旧 `format_combo`：无修饰或非 75% 安全主键返回 `None`。
    pub fn format_75_safe(&self) -> Option<String> {
        if self.modifiers == 0 {
            return None;
        }
        let label = safe_key_label(self.vk)?;
        let text = self.with_label(&label);
        Some(text)
    }

    fn with_label(&self, label: &str) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers & MOD_CONTROL != 0 {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt".to_string());
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift".to_string());
        }
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win".to_string());
        }
        parts.push(label.to_string());
        parts.join("+")
    }
}

impl std::fmt::Display for HotkeyCombo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_config_string())
    }
}

/// 默认动作与组合字符串，与旧 `DEFAULT_HOTKEYS` 保持一致（顺序同旧版）。
pub const DEFAULT_BINDINGS: &[(&str, &str)] = &[
    ("fit", "Ctrl+Alt+F"),
    ("reprobe", "Ctrl+Alt+Shift+F"),
    ("save", "Ctrl+Alt+S"),
    ("undo", "Ctrl+Alt+Z"),
    ("cycle_stack", "Ctrl+Alt+."),
    ("cycle_stack_back", "Ctrl+Alt+,"),
    ("arrange", "Ctrl+Alt+L"),
    ("video_fit", "Ctrl+Alt+V"),
    ("toggle_capsule", "Ctrl+Alt+E"),
    ("open_settings", "Ctrl+Alt+O"),
];

/// 动作名 → 组合的绑定表；有序映射保证任何输出顺序确定。
pub type BindingTable = BTreeMap<String, HotkeyCombo>;

/// 十个默认绑定的类型化版本。
pub fn default_bindings() -> BindingTable {
    DEFAULT_BINDINGS
        .iter()
        .map(|(action, text)| {
            let combo = HotkeyCombo::parse(text).expect("默认组合必须是合法的规范字符串");
            ((*action).to_string(), combo)
        })
        .collect()
}

/// 同一组合被多个动作占用的组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub combo: HotkeyCombo,
    pub actions: Vec<String>,
}

/// 某动作命中了保留组合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReservedConflict {
    pub action: String,
    pub combo: HotkeyCombo,
}

/// 冲突全量报告：内部重复与保留冲突分开呈现，便于界面逐项提示。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictReport {
    pub internal_duplicates: Vec<DuplicateGroup>,
    pub reserved: Vec<ReservedConflict>,
}

impl ConflictReport {
    /// 两类冲突都为空时才干净。
    pub fn is_clean(&self) -> bool {
        self.internal_duplicates.is_empty() && self.reserved.is_empty()
    }
}

/// 系统保留组合。旧版无保留表，唯一被点名避开的是 `Win+L` 锁屏，
/// 故只收录这一条；其余外部占用留给平台层试探注册发现。
pub const RESERVED_COMBOS: &[HotkeyCombo] = &[HotkeyCombo::from_raw(MOD_WIN, 0x4C)];

/// 对全表做冲突检测（比较已是规范化后的组合，天然不受书写顺序影响）。
pub fn find_conflicts(bindings: &BindingTable, reserved: &[HotkeyCombo]) -> ConflictReport {
    let mut by_combo: BTreeMap<HotkeyCombo, Vec<String>> = BTreeMap::new();
    let mut reserved_hits: Vec<ReservedConflict> = Vec::new();
    for (action, combo) in bindings {
        by_combo.entry(*combo).or_default().push(action.clone());
        if reserved.contains(combo) {
            reserved_hits.push(ReservedConflict {
                action: action.clone(),
                combo: *combo,
            });
        }
    }
    let internal_duplicates = by_combo
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|(combo, actions)| DuplicateGroup { combo, actions })
        .collect();
    ConflictReport {
        internal_duplicates,
        reserved: reserved_hits,
    }
}

/// 查单组合是否被表内其他动作（忽略 `ignore` 自身）占用，返回首个动作名。
pub fn find_conflict(
    combo: &HotkeyCombo,
    bindings: &BindingTable,
    ignore: Option<&str>,
) -> Option<String> {
    bindings
        .iter()
        .find(|(action, held)| *held == combo && ignore != Some(action.as_str()))
        .map(|(action, _)| action.clone())
}

/// 一步重绑动作（纯数据，平台层照单执行）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindStep {
    Unregister { action: String, combo: HotkeyCombo },
    Register { action: String, combo: HotkeyCombo },
}

impl RebindStep {
    pub fn action(&self) -> &str {
        match self {
            Self::Unregister { action, .. } | Self::Register { action, .. } => action,
        }
    }

    pub fn combo(&self) -> HotkeyCombo {
        match self {
            Self::Unregister { combo, .. } | Self::Register { combo, .. } => *combo,
        }
    }

    pub fn is_register(&self) -> bool {
        matches!(self, Self::Register { .. })
    }
}

/// 批量重绑被拒及原因（结构化明细，不产出半截计划）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindError {
    TargetDuplicates(Vec<DuplicateGroup>),
    TargetReserved(Vec<ReservedConflict>),
}

impl std::fmt::Display for RebindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TargetDuplicates(groups) => {
                write!(f, "目标绑定表存在 {} 组内部重复", groups.len())
            }
            Self::TargetReserved(hits) => write!(f, "目标绑定表命中 {} 项保留组合", hits.len()),
        }
    }
}

impl std::error::Error for RebindError {}

/// 一次批量重绑计划：步骤恒为“先注销全部变更旧键，再注册全部新键”。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebindPlan {
    steps: Vec<RebindStep>,
    current: BindingTable,
    target: BindingTable,
}

impl RebindPlan {
    pub fn steps(&self) -> &[RebindStep] {
        &self.steps
    }

    pub fn current(&self) -> &BindingTable {
        &self.current
    }

    pub fn target(&self) -> &BindingTable {
        &self.target
    }

    /// 变更动作集（新增、删除或组合变化），按动作名排序确定地给出。
    pub fn changed_actions(&self) -> Vec<String> {
        changed_actions(&self.current, &self.target)
    }

    /// 已成功执行前缀 `completed` 步后（通常为某次注册失败时）回到原状态的步骤。
    /// 先算出执行前缀后的实际状态，再产出“注销已换新者、注册原键者”的恢复序列；
    /// 前缀落在注销阶段时尚未注销的动作保持原样，不重复操作。
    pub fn rollback_steps(&self, completed: usize) -> Vec<RebindStep> {
        let done = completed.min(self.steps.len());
        let mut state = self.current.clone();
        for step in &self.steps[..done] {
            match step {
                RebindStep::Unregister { action, .. } => {
                    state.remove(action);
                }
                RebindStep::Register { action, combo } => {
                    state.insert(action.clone(), *combo);
                }
            }
        }
        let changed = self.changed_actions();
        let mut rollback: Vec<RebindStep> = Vec::new();
        for action in &changed {
            if let Some(held) = state.get(action) {
                if self.current.get(action) != Some(held) {
                    rollback.push(RebindStep::Unregister {
                        action: action.clone(),
                        combo: *held,
                    });
                }
            }
        }
        for action in &changed {
            if let Some(original) = self.current.get(action) {
                if state.get(action) != Some(original) {
                    rollback.push(RebindStep::Register {
                        action: action.clone(),
                        combo: *original,
                    });
                }
            }
        }
        rollback
    }
}

fn changed_actions(current: &BindingTable, target: &BindingTable) -> Vec<String> {
    let keys: BTreeSet<&String> = current.keys().chain(target.keys()).collect();
    keys.into_iter()
        .filter(|action| current.get(*action) != target.get(*action))
        .cloned()
        .collect()
}

/// 给定当前与目标绑定表，产出有序重绑计划。先全表校验目标；
/// 两阶段步骤保证互换/循环换位时无人被未释放的旧绑定挡住。
pub fn plan_rebind(
    current: &BindingTable,
    target: &BindingTable,
    reserved: &[HotkeyCombo],
) -> Result<RebindPlan, RebindError> {
    let report = find_conflicts(target, reserved);
    if !report.internal_duplicates.is_empty() {
        return Err(RebindError::TargetDuplicates(report.internal_duplicates));
    }
    if !report.reserved.is_empty() {
        return Err(RebindError::TargetReserved(report.reserved));
    }
    let changed = changed_actions(current, target);
    let mut steps: Vec<RebindStep> = Vec::new();
    for action in &changed {
        if let Some(combo) = current.get(action) {
            steps.push(RebindStep::Unregister {
                action: action.clone(),
                combo: *combo,
            });
        }
    }
    for action in &changed {
        if let Some(combo) = target.get(action) {
            steps.push(RebindStep::Register {
                action: action.clone(),
                combo: *combo,
            });
        }
    }
    Ok(RebindPlan {
        steps,
        current: current.clone(),
        target: target.clone(),
    })
}

/// 生成“重置为默认”的目标表：仅改在册动作，`names=None` 表示全部已知默认动作。
pub fn reset_target(current: &BindingTable, names: Option<&[&str]>) -> BindingTable {
    let defaults = default_bindings();
    let mut target = current.clone();
    match names {
        Some(list) => {
            for name in list {
                if let Some(combo) = defaults.get(*name) {
                    if target.contains_key(*name) {
                        target.insert((*name).to_string(), *combo);
                    }
                }
            }
        }
        None => {
            for (action, combo) in &defaults {
                if target.contains_key(action) {
                    target.insert(action.clone(), *combo);
                }
            }
        }
    }
    target
}
