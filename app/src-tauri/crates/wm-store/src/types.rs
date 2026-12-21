//! 设置存储的公共类型：枚举的线缆值、错误与旧版导入报告。
//!
//! 为什么枚举值在这里手写一遍而不是从前端类型生成：77 号契约决定用
//! “共享 JSON 样例为真源、双端手写类型对拍”的方式，样例测试会锁住漂移。

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use wm_core::hotkey::{DuplicateGroup, HotkeyCombo, ReservedConflict};

/// 当前数据库 Schema 版本（`PRAGMA user_version`）。
/// v2 新增 `manual_geometry` 表（#166），v1 库开库时无损增量迁移，不动既有表数据。
pub const CURRENT_SCHEMA_VERSION: u32 = 3;

/// 内置隐私（仅本地）应用：规则 6 要求微信类应用永不截图、不上云，
/// 故读取与写入都强制保留，不可由用户列表移除。
pub const BUILTIN_PRIVACY_APPS: &[&str] = &["wechat.exe", "weixin.exe"];

/// 窗口背景效果（77 契约 `windowBackground`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBackground {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

#[allow(clippy::should_implement_trait)] // 返回 Option 的内部解析与 Trait 的 Result 形并存，见 FromStr 实现
impl WindowBackground {
    /// 全部取值（顺序与契约样例枚举段一致）。
    pub const ALL: [Self; 4] = [Self::Mica, Self::MicaAlt, Self::Acrylic, Self::Solid];

    /// 线缆字符串。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
            Self::Solid => "solid",
        }
    }

    /// 从线缆字符串解析；未知值返回 `None` 交调用方决定回退或报错。
    pub fn from_str(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

impl std::str::FromStr for WindowBackground {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        WindowBackground::from_str(s).ok_or(())
    }
}

/// 动效档位（77 契约 `motionLevel`）：只传抽象档位，数值映射归前端设计规范。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionLevel {
    Off,
    Reduced,
    #[default]
    Full,
}

#[allow(clippy::should_implement_trait)]
impl MotionLevel {
    /// 全部取值（顺序与契约样例枚举段一致）。
    pub const ALL: [Self; 3] = [Self::Off, Self::Reduced, Self::Full];

    /// 线缆字符串。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Reduced => "reduced",
            Self::Full => "full",
        }
    }

    /// 从线缆字符串解析；未知值返回 `None`。
    pub fn from_str(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

impl std::str::FromStr for MotionLevel {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        MotionLevel::from_str(s).ok_or(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitOnboarding {
    Unseen,
    KeptOff,
    Enabled,
}

impl Default for AutoFitOnboarding {
    fn default() -> Self {
        Self::Unseen
    }
}

impl AutoFitOnboarding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unseen => "unseen",
            Self::KeptOff => "kept_off",
            Self::Enabled => "enabled",
        }
    }
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "unseen" => Some(Self::Unseen),
            "kept_off" => Some(Self::KeptOff),
            "enabled" => Some(Self::Enabled),
            _ => None,
        }
    }
}

/// 应用设置（77 契约 `Settings`）：默认 `mica` + `full`，与样例 `get_settings` 一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub window_background: WindowBackground,
    pub motion_level: MotionLevel,
    #[serde(default, skip_serializing_if = "is_unseen_onboarding")]
    pub auto_fit_onboarding: AutoFitOnboarding,
}

fn is_unseen_onboarding(value: &AutoFitOnboarding) -> bool {
    *value == AutoFitOnboarding::Unseen
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            window_background: WindowBackground::Mica,
            motion_level: MotionLevel::Full,
            auto_fit_onboarding: AutoFitOnboarding::Unseen,
        }
    }
}

/// 热键动作（77/78 共用动作名表，线缆值一字不差）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    Fit,
    Reprobe,
    Save,
    Undo,
    CycleStack,
    CycleStackBack,
    Arrange,
    VideoFit,
    ToggleCapsule,
    OpenSettings,
}

#[allow(clippy::should_implement_trait)]
impl HotkeyAction {
    /// 全部动作，顺序即契约样例 `hotkeyAction` 枚举段的顺序，
    /// 也是旧版导入逐动作解析与降级的先后顺序（先到者占键）。
    pub const ALL: [Self; 10] = [
        Self::Fit,
        Self::Reprobe,
        Self::Save,
        Self::Undo,
        Self::CycleStack,
        Self::CycleStackBack,
        Self::Arrange,
        Self::VideoFit,
        Self::ToggleCapsule,
        Self::OpenSettings,
    ];

    /// 线缆字符串（与 77 契约、78 `BindingTable` 的键一致）。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::Reprobe => "reprobe",
            Self::Save => "save",
            Self::Undo => "undo",
            Self::CycleStack => "cycle_stack",
            Self::CycleStackBack => "cycle_stack_back",
            Self::Arrange => "arrange",
            Self::VideoFit => "video_fit",
            Self::ToggleCapsule => "toggle_capsule",
            Self::OpenSettings => "open_settings",
        }
    }

    /// 从线缆字符串解析；未知动作返回 `None`（契约要求表外动作在接入层拒绝）。
    pub fn from_str(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// 该动作的默认组合（取自 78 的默认绑定表，保证与旧 `DEFAULT_HOTKEYS` 一致）。
    pub fn default_combo(&self) -> HotkeyCombo {
        wm_core::hotkey::default_bindings()
            .get(self.as_str())
            .copied()
            // 默认表含全部十个动作由 78 的测试锁定；此处 panic 只可能源于 wm-core 默认表被改坏。
            .expect("默认绑定表必须包含全部动作")
    }
}

impl std::str::FromStr for HotkeyAction {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        HotkeyAction::from_str(s).ok_or(())
    }
}

/// 存储层热键表：整表语义，缺失动作或 `None` 都表示解绑（对齐 77 的 `chord: null`）。
pub type StoredHotkeyTable = BTreeMap<HotkeyAction, Option<HotkeyCombo>>;

/// 全部动作为默认键的存储表（新库初始化与旧版导入回退共用）。
pub fn default_stored_table() -> StoredHotkeyTable {
    HotkeyAction::ALL
        .into_iter()
        .map(|action| (action, Some(action.default_combo())))
        .collect()
}

/// 存储错误。变体只携带定位所需的结构化信息与静态字段名，
/// 不回显用户输入文本、窗口标题或路径（`chord` 是配置键名，不是内容数据）。
/// 注意：`Debug` 不能用自动推导——`Io`/`Sqlite` 的底层错误文本可能带
/// 用户名路径（如打开失败时 rusqlite 回显的完整文件路径），故下方手写
/// `Debug` 对这两个变体只输出错误码/类别，绝不透传底层消息。
pub enum StoreError {
    /// 数据库版本高于当前支持（防止旧二进制误开未来库静默损坏）。
    UnsupportedSchemaVersion {
        found: u32,
    },
    /// 库内已存值无法按当前契约解释（如未知枚举线缆值），或手动几何记录字段
    /// 不合法（键/DPI/尺寸/偏移校验失败）。`field` 是静态字段名，绝不拼入原始值。
    CorruptData {
        field: &'static str,
    },
    /// 组合不适合持久化（仅 Shift 等，不含 Ctrl/Alt/Win）。
    HotkeyNotPersistent {
        action: HotkeyAction,
        chord: HotkeyCombo,
    },
    /// 整表内存在规范化后同键的多个动作。
    HotkeyConflict {
        groups: Vec<DuplicateGroup>,
    },
    /// 整表命中保留组合（当前只有 `Win+L`）。
    HotkeyReserved {
        hits: Vec<ReservedConflict>,
    },
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
}

/// 手写 `Debug`：结构化变体如实展示字段；`Sqlite` 只露 SQLite 错误码、
/// `Io` 只露 `ErrorKind`，底层消息文本（可能含用户目录路径）一律不透传，
/// 保证任何 `{:?}` 日志都不会把路径或自由文本写出去（任务书隐私约束）。
impl fmt::Debug for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion { found } => f
                .debug_struct("UnsupportedSchemaVersion")
                .field("found", found)
                .finish(),
            Self::CorruptData { field } => {
                f.debug_struct("CorruptData").field("field", field).finish()
            }
            Self::HotkeyNotPersistent { action, chord } => f
                .debug_struct("HotkeyNotPersistent")
                .field("action", action)
                .field("chord", chord)
                .finish(),
            Self::HotkeyConflict { groups } => f
                .debug_struct("HotkeyConflict")
                .field("groups", groups)
                .finish(),
            Self::HotkeyReserved { hits } => f
                .debug_struct("HotkeyReserved")
                .field("hits", hits)
                .finish(),
            Self::Sqlite(err) => write!(f, "Sqlite(error_code={:?})", err.sqlite_error_code()),
            Self::Io(err) => write!(f, "Io(kind={:?})", err.kind()),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion { found } => {
                write!(
                    f,
                    "不支持的数据库版本: {found}（当前仅支持 <= {CURRENT_SCHEMA_VERSION}）"
                )
            }
            Self::CorruptData { field } => write!(f, "数据库字段 {field} 的值无法识别"),
            Self::HotkeyNotPersistent { action, chord } => {
                write!(f, "动作 {} 的组合 {} 不适合持久化", action.as_str(), chord)
            }
            Self::HotkeyConflict { groups } => {
                write!(f, "热键表存在 {} 组重复绑定", groups.len())
            }
            Self::HotkeyReserved { hits } => {
                write!(f, "热键表有 {} 项命中系统保留组合", hits.len())
            }
            Self::Sqlite(_) => write!(f, "SQLite 存储失败"),
            Self::Io(_) => write!(f, "文件读写失败"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// 旧版导入来源（与 `legacy_import_meta.source` 的落库文本一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyImportSource {
    SettingsJson,
    ProfilesDb,
}

impl LegacyImportSource {
    /// 落库文本（稳定码，不含路径）。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SettingsJson => "settings_json",
            Self::ProfilesDb => "profiles_db",
        }
    }
}

/// 一次旧版导入后的单来源状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportStatus {
    /// 已完成导入并写入新版数据与导入标记。
    Imported,
    /// 此前已导入过：本次不改动现有新版数据。
    AlreadyDone,
    /// 旧文件不存在：不写导入标记，旧文件之后出现仍可再导入。
    NotFound,
    /// 旧文件损坏或不可读：保留现有（新库时为默认）数据，只记标记防重复警告。
    CorruptedFallback,
}

impl ImportStatus {
    /// 落库文本（稳定码）。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Imported => "imported",
            Self::AlreadyDone => "already_done",
            Self::NotFound => "not_found",
            Self::CorruptedFallback => "corrupted_fallback",
        }
    }
}

/// 导入降级的稳定码：只用枚举短码，不携带旧文件内容与路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportWarningCode {
    /// `settings.json` 无法解析或顶层非对象。
    CorruptedJson,
    /// 旧热键字符串无法解析。
    InvalidHotkey,
    /// 旧热键能解析但不适合持久化（仅 Shift 等）。
    NotPersistentHotkey,
    /// 旧热键与先到动作规范化后重复（含缺失回退默认键时默认键已被占）。
    DuplicateHotkey,
    /// 旧热键命中保留组合 `Win+L`。
    ReservedHotkey,
    /// 旧库文件无法打开或不可读。
    SourceUnavailable,
    /// 旧 `profiles` 表不存在或不可读。
    ProfilesTableUnavailable,
    /// 旧 `envelopes` 表不存在或不可读。
    EnvelopesTableUnavailable,
    /// `profiles` 行字段非法被跳过（一行一码）。
    InvalidProfileRow,
    /// `envelope` 行字段非法被跳过（一行一码）。
    InvalidEnvelopeRow,
}

impl ImportWarningCode {
    /// 稳定码文本（蛇形短码，可直接进日志与对拍样例）。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CorruptedJson => "corrupted_json",
            Self::InvalidHotkey => "invalid_hotkey",
            Self::NotPersistentHotkey => "not_persistent_hotkey",
            Self::DuplicateHotkey => "duplicate_hotkey",
            Self::ReservedHotkey => "reserved_hotkey",
            Self::SourceUnavailable => "source_unavailable",
            Self::ProfilesTableUnavailable => "profiles_table_unavailable",
            Self::EnvelopesTableUnavailable => "envelopes_table_unavailable",
            Self::InvalidProfileRow => "invalid_profile_row",
            Self::InvalidEnvelopeRow => "invalid_envelope_row",
        }
    }
}

/// 一条导入降级记录：动作可为空（如整表损坏、行级问题），码为稳定枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportWarning {
    pub action: Option<HotkeyAction>,
    pub code: ImportWarningCode,
}

impl ImportWarning {
    /// 与动作无关的警告（整文件/整表/行级问题）。
    pub fn general(code: ImportWarningCode) -> Self {
        Self { action: None, code }
    }

    /// 与某个热键动作有关的警告。
    pub fn for_action(action: HotkeyAction, code: ImportWarningCode) -> Self {
        Self {
            action: Some(action),
            code,
        }
    }
}

/// 单个旧版来源的导入结果。
/// `imported_count` 语义：`settings_json` 为最终落库为已绑定（`Some`）的动作数；
/// `profiles_db` 为实际插入 `imported_profiles` + `imported_envelopes` 的行数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacySourceReport {
    pub source: LegacyImportSource,
    pub status: ImportStatus,
    pub imported_count: usize,
    pub warnings: Vec<ImportWarning>,
}

impl LegacySourceReport {
    /// 警告条数（与落库 `warning_count` 一致）。
    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }
}

/// 一次 `import_legacy_if_needed` 的完整报告：两来源各一份，互不影响成败。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyImportReport {
    pub settings_json: LegacySourceReport,
    pub profiles_db: LegacySourceReport,
}
