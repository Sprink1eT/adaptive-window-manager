//! 旧版 `settings.json` 的纯解析：迁移、逐动作降级与隐私名单提取（不落库）。
//! 与落库事务分离，是为了让降级规则可以脱离数据库独立对拍。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Map, Value};
use wm_core::hotkey::{HotkeyCombo, HotkeyError, RESERVED_COMBOS};

use crate::types::{
    HotkeyAction, ImportWarning, ImportWarningCode, MotionLevel, StoredHotkeyTable,
};

/// `settings.json` 解析后的内存结果（尚未落库）。
pub(crate) struct ResolvedSettings {
    pub(crate) motion_level: MotionLevel,
    pub(crate) hotkey_table: StoredHotkeyTable,
    pub(crate) privacy_apps: Vec<String>,
    pub(crate) warnings: Vec<ImportWarning>,
}

impl ResolvedSettings {
    /// 最终绑定上的动作数（`settings_json` 的 `imported_count` 语义）。
    pub(crate) fn bound_count(&self) -> usize {
        self.hotkey_table.values().filter(|c| c.is_some()).count()
    }
}

/// 纯解析：对象 → 档位 + 降级后的热键整表 + 隐私名单（原始字符串层）+ 警告。
/// 与旧版两步对齐：先反引号迁移（仅无迁移标记的老配置），再逐动作校验降级。
pub(crate) fn resolve_legacy_settings(obj: &Map<String, Value>) -> ResolvedSettings {
    // 旧版仅 motion_style == "off" 关闭动效，其余有效值都开；新版只保留 Off 其余归 Full。
    let motion_level = if obj.get("motion_style").and_then(Value::as_str) == Some("off") {
        MotionLevel::Off
    } else {
        MotionLevel::Full
    };
    let raw_hotkeys = migrated_raw_hotkeys(obj);
    let (hotkey_table, warnings) = resolve_hotkey_table(&raw_hotkeys);
    // 隐私名单：旧文件里是非字符串的项直接跳过（宽进），规范化与强制内置在合并时统一做。
    let privacy_apps: Vec<String> = match obj.get("local_only_apps") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect(),
        _ => Vec::new(),
    };
    // 警告顺序即生成顺序（只有逐动作降级这一处来源）。
    ResolvedSettings {
        motion_level,
        hotkey_table,
        privacy_apps,
        warnings,
    }
}

/// 旧反引号默认迁移（镜像 `settings.py::_migrate_legacy_hotkeys`）：
/// 仅当旧 JSON 不含 `hotkey_migration_notice` 键、且叠放绑定仍是旧反引号默认、
/// 且目标新默认未被其他动作规范化占用时才迁移；冲突时保留旧绑定，
/// 避免制造内部冲突（保旧的那条之后仍是合法持久化组合）。
fn migrated_raw_hotkeys(obj: &Map<String, Value>) -> BTreeMap<String, String> {
    let mut updated: BTreeMap<String, String> = BTreeMap::new();
    if let Some(Value::Object(hotkeys)) = obj.get("hotkeys") {
        for action in HotkeyAction::ALL {
            if let Some(text) = hotkeys.get(action.as_str()).and_then(Value::as_str) {
                updated.insert(action.as_str().to_string(), text.to_string());
            }
        }
    }
    if obj.contains_key("hotkey_migration_notice") {
        return updated;
    }
    for (action, legacy_sets) in legacy_backquote_sets() {
        let Some(raw) = updated.get(action.as_str()).cloned() else {
            continue;
        };
        if !legacy_sets.contains(&token_set(&raw)) {
            continue;
        }
        let target = action.default_combo();
        if occupied_signatures(&updated, action).contains(&ComboSignature::Combo(target)) {
            continue;
        }
        updated.insert(action.as_str().to_string(), target.to_config_string());
    }
    updated
}

/// 旧反引号默认的令牌集合（小写、去空白后的整串拆分结果，与旧版逐项一致）。
fn legacy_backquote_sets() -> [(HotkeyAction, Vec<BTreeSet<String>>); 2] {
    let set =
        |parts: &[&str]| -> BTreeSet<String> { parts.iter().map(|p| (*p).to_string()).collect() };
    [
        (
            HotkeyAction::CycleStack,
            vec![
                set(&["ctrl", "alt", "`"]),
                set(&["control", "alt", "`"]),
                set(&["ctrl", "alt", "backquote"]),
                set(&["control", "alt", "backquote"]),
            ],
        ),
        (
            HotkeyAction::CycleStackBack,
            vec![
                set(&["ctrl", "alt", "shift", "`"]),
                set(&["control", "alt", "shift", "`"]),
                set(&["ctrl", "alt", "shift", "backquote"]),
                set(&["control", "alt", "shift", "backquote"]),
            ],
        ),
    ]
}

/// 把组合字符串拆成小写令牌集（旧版迁移判等与签名兜底共用同一种拆法）。
fn token_set(raw: &str) -> BTreeSet<String> {
    raw.split('+')
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .collect()
}

/// 迁移判重签名：能解析的用规范化组合，解析不了的用令牌集（与旧版双轨签名一致，
/// 这样无法解析的占用项不会误判成与目标默认键相同）。
#[derive(PartialEq, Eq, Hash)]
enum ComboSignature {
    Combo(HotkeyCombo),
    Tokens(BTreeSet<String>),
}

fn combo_signature(raw: &str) -> ComboSignature {
    match HotkeyCombo::parse(raw) {
        Ok(combo) => ComboSignature::Combo(combo),
        Err(_) => ComboSignature::Tokens(token_set(raw)),
    }
}

/// 收集除 `exclude` 外全部已知动作的占用签名（缺失/空串按旧版规则顶上默认键，
/// 与旧 `_occupied_hotkey_signatures` 相同）。
fn occupied_signatures(
    updated: &BTreeMap<String, String>,
    exclude: HotkeyAction,
) -> HashSet<ComboSignature> {
    let mut occupied = HashSet::new();
    for action in HotkeyAction::ALL {
        if action == exclude {
            continue;
        }
        let raw = updated
            .get(action.as_str())
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| action.default_combo().to_config_string());
        occupied.insert(combo_signature(&raw));
    }
    occupied
}

/// 逐动作降级解析（按 `HotkeyAction::ALL` 顺序，先到者占键）：
/// 非法/非持久化/命中保留键/与先到者重复 → 警告 + 回退该动作默认键；
/// 默认键也被占则置 `None`（解绑），保证落库表零冲突。
/// 缺失/非字符串/空串与旧版 `validate` 相同：按默认键处理（默认键被占时同理降级并警告）。
fn resolve_hotkey_table(raw: &BTreeMap<String, String>) -> (StoredHotkeyTable, Vec<ImportWarning>) {
    let mut table: StoredHotkeyTable = BTreeMap::new();
    let mut taken: HashSet<HotkeyCombo> = HashSet::new();
    let mut warnings: Vec<ImportWarning> = Vec::new();
    for action in HotkeyAction::ALL {
        let candidate = raw
            .get(action.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let chosen = match candidate {
            None => fallback_combo(action, &taken, &mut warnings, true),
            Some(text) => match HotkeyCombo::parse_persistent(text) {
                Ok(combo) if RESERVED_COMBOS.contains(&combo) => {
                    warnings.push(ImportWarning::for_action(
                        action,
                        ImportWarningCode::ReservedHotkey,
                    ));
                    fallback_combo(action, &taken, &mut warnings, false)
                }
                Ok(combo) if taken.contains(&combo) => {
                    warnings.push(ImportWarning::for_action(
                        action,
                        ImportWarningCode::DuplicateHotkey,
                    ));
                    fallback_combo(action, &taken, &mut warnings, false)
                }
                Ok(combo) => Some(combo),
                Err(HotkeyError::NotPersistent(_)) => {
                    warnings.push(ImportWarning::for_action(
                        action,
                        ImportWarningCode::NotPersistentHotkey,
                    ));
                    fallback_combo(action, &taken, &mut warnings, false)
                }
                Err(_) => {
                    warnings.push(ImportWarning::for_action(
                        action,
                        ImportWarningCode::InvalidHotkey,
                    ));
                    fallback_combo(action, &taken, &mut warnings, false)
                }
            },
        };
        if let Some(combo) = chosen {
            taken.insert(combo);
        }
        table.insert(action, chosen);
    }
    (table, warnings)
}

/// 降级回退：默认键未被占（且不是保留键）就用默认键，否则解绑。
/// `warn_if_taken` 只用于“缺失项顶默认键却被占”的情形——那是一次真实的
/// 重复占用需要留痕；已有前置警告的失败路径不叠加第二条警告。
fn fallback_combo(
    action: HotkeyAction,
    taken: &HashSet<HotkeyCombo>,
    warnings: &mut Vec<ImportWarning>,
    warn_if_taken: bool,
) -> Option<HotkeyCombo> {
    let default = action.default_combo();
    if taken.contains(&default) || RESERVED_COMBOS.contains(&default) {
        if warn_if_taken {
            warnings.push(ImportWarning::for_action(
                action,
                ImportWarningCode::DuplicateHotkey,
            ));
        }
        None
    } else {
        Some(default)
    }
}
