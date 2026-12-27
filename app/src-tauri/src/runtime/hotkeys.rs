//! 热键纯接线：已保存表与实际注册表分离的映射与整表校验。
//!
//! 严格按 77/83c：缺失动作等于解绑；重复动作在形状层拒绝；逐条
//! `parse_persistent` 并穷尽映射 `HotkeyError` 变体；内部重复/保留命中
//! 类型化拒绝且不碰系统与库。重绑执行与落盘回滚见 `hotkey_apply`。

use std::collections::BTreeMap;
use std::sync::Mutex;

use wm_core::hotkey::{find_conflicts, BindingTable, HotkeyCombo, HotkeyError, RESERVED_COMBOS};
use wm_store::{HotkeyAction as StoreAction, StoredHotkeyTable};

use crate::ipc::error::IpcError;
use crate::ipc::types::{
    HotkeyAction as IpcHotkeyAction, HotkeyBinding, HotkeyDuplicateGroup, HotkeyErrorCode,
    HotkeyReservedHit, SetHotkeyBindingsRequest,
};

use super::LaunchMode;

/// 平台热键控制面错误：只带静态码，不回传平台自由文本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyControlError {
    Failed(&'static str),
}

impl std::fmt::Display for HotkeyControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(code) => f.write_str(code),
        }
    }
}
impl std::error::Error for HotkeyControlError {}

type ControlResult<T> = Result<T, HotkeyControlError>;

/// 启动跳过一条的匿名记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedHotkeyRt {
    pub action: String,
    pub combo: String,
    pub reason: &'static str,
    pub last_error: Option<u32>,
}

/// 启动注册报告（镜像 83a 的结构化报告，平台无关）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupReportRt {
    pub registered: Vec<String>,
    pub skipped: Vec<SkippedHotkeyRt>,
}

/// 运行中重绑的终态（镜像 83a；`active` 为当场可确认的实际注册表）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindOutcomeRt {
    Applied {
        active: BindingTable,
    },
    RolledBack {
        failed_action: String,
        failed_combo: HotkeyCombo,
        active: BindingTable,
    },
    RollbackFailed {
        failed_action: String,
        failed_combo: HotkeyCombo,
        active: BindingTable,
    },
}

/// 平台热键控制面：生产实现是 83a 的单线程消息泵运行时，测试实现是 Fake 引擎。
// `set_paused` 是 83a 契约面（暂停态由引擎内部处理），运行时暂无调用点。
#[allow(dead_code)]
pub trait HotkeyControl: Send + Sync {
    fn register_startup(&self, entries: &BindingTable) -> ControlResult<StartupReportRt>;
    fn active_registered(&self) -> ControlResult<BindingTable>;
    fn rebind_atomic(&self, target: &BindingTable) -> ControlResult<RebindOutcomeRt>;
    fn restore_snapshot(&self, snapshot: &BindingTable) -> ControlResult<RebindOutcomeRt>;
    fn set_paused(&self, paused: bool) -> ControlResult<()>;
    fn shutdown(&self);
}

/// 空操作控制面（普通启动零热键注册与非 Windows 占位共用）：不触碰任何系统热键。
pub struct NoopHotkeyControl {
    active: Mutex<BindingTable>,
    paused: Mutex<bool>,
}

impl NoopHotkeyControl {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(BTreeMap::new()),
            paused: Mutex::new(false),
        }
    }
}

impl Default for NoopHotkeyControl {
    fn default() -> Self {
        Self::new()
    }
}

fn lock_failed() -> HotkeyControlError {
    HotkeyControlError::Failed("lock_poisoned")
}

impl HotkeyControl for NoopHotkeyControl {
    fn register_startup(&self, entries: &BindingTable) -> ControlResult<StartupReportRt> {
        self.active
            .lock()
            .map_err(|_| lock_failed())?
            .extend(entries.iter().map(|(k, v)| (k.clone(), *v)));
        Ok(StartupReportRt {
            registered: entries.keys().cloned().collect(),
            skipped: Vec::new(),
        })
    }

    fn active_registered(&self) -> ControlResult<BindingTable> {
        self.active
            .lock()
            .map(|a| a.clone())
            .map_err(|_| lock_failed())
    }

    fn rebind_atomic(&self, target: &BindingTable) -> ControlResult<RebindOutcomeRt> {
        let mut active = self.active.lock().map_err(|_| lock_failed())?;
        *active = target.clone();
        Ok(RebindOutcomeRt::Applied {
            active: active.clone(),
        })
    }

    fn restore_snapshot(&self, snapshot: &BindingTable) -> ControlResult<RebindOutcomeRt> {
        self.rebind_atomic(snapshot)
    }

    fn set_paused(&self, paused: bool) -> ControlResult<()> {
        *self.paused.lock().map_err(|_| lock_failed())? = paused;
        Ok(())
    }

    fn shutdown(&self) {
        if let Ok(mut active) = self.active.lock() {
            active.clear();
        }
    }
}

/// IPC 动作 → 存储动作（穷尽 match，新增枚举变体时编译即拦截）。
pub fn ipc_to_store_action(action: IpcHotkeyAction) -> StoreAction {
    match action {
        IpcHotkeyAction::Fit => StoreAction::Fit,
        IpcHotkeyAction::Reprobe => StoreAction::Reprobe,
        IpcHotkeyAction::Save => StoreAction::Save,
        IpcHotkeyAction::Undo => StoreAction::Undo,
        IpcHotkeyAction::CycleStack => StoreAction::CycleStack,
        IpcHotkeyAction::CycleStackBack => StoreAction::CycleStackBack,
        IpcHotkeyAction::Arrange => StoreAction::Arrange,
        IpcHotkeyAction::VideoFit => StoreAction::VideoFit,
        IpcHotkeyAction::ToggleCapsule => StoreAction::ToggleCapsule,
        IpcHotkeyAction::OpenSettings => StoreAction::OpenSettings,
    }
}

/// 存储动作 → IPC 动作（穷尽 match，双向锁定防漂移）。
pub fn store_to_ipc_action(action: StoreAction) -> IpcHotkeyAction {
    match action {
        StoreAction::Fit => IpcHotkeyAction::Fit,
        StoreAction::Reprobe => IpcHotkeyAction::Reprobe,
        StoreAction::Save => IpcHotkeyAction::Save,
        StoreAction::Undo => IpcHotkeyAction::Undo,
        StoreAction::CycleStack => IpcHotkeyAction::CycleStack,
        StoreAction::CycleStackBack => IpcHotkeyAction::CycleStackBack,
        StoreAction::Arrange => IpcHotkeyAction::Arrange,
        StoreAction::VideoFit => IpcHotkeyAction::VideoFit,
        StoreAction::ToggleCapsule => IpcHotkeyAction::ToggleCapsule,
        StoreAction::OpenSettings => IpcHotkeyAction::OpenSettings,
    }
}

fn ipc_action_from_name(name: &str) -> Option<IpcHotkeyAction> {
    StoreAction::from_str(name).map(store_to_ipc_action)
}

/// 78 的 `HotkeyError` 变体 → 77 线缆码（穷尽 match，绝不解析错误文案）。
pub fn hotkey_error_code(error: &HotkeyError) -> HotkeyErrorCode {
    match error {
        HotkeyError::Empty => HotkeyErrorCode::Empty,
        HotkeyError::EmptyToken(_) => HotkeyErrorCode::EmptyToken,
        HotkeyError::DuplicateModifier(_) => HotkeyErrorCode::DuplicateModifier,
        HotkeyError::UnsupportedKey(_) => HotkeyErrorCode::UnsupportedKey,
        HotkeyError::MultiplePrimaryKeys(_) => HotkeyErrorCode::MultiplePrimaryKeys,
        HotkeyError::MissingPrimaryKey(_) => HotkeyErrorCode::MissingPrimaryKey,
        HotkeyError::MissingModifier(_) => HotkeyErrorCode::MissingModifier,
        HotkeyError::NotPersistent(_) => HotkeyErrorCode::NotPersistent,
        HotkeyError::UnknownModifierBits(_) => HotkeyErrorCode::UnknownModifierBits,
        HotkeyError::UnsupportedVirtualKey(_) => HotkeyErrorCode::UnsupportedVirtualKey,
    }
}

/// 已保存表 → IPC 绑定表（固定十动作顺序，缺席即 `None`）。
pub fn saved_table_to_ipc(table: &StoredHotkeyTable) -> Vec<HotkeyBinding> {
    StoreAction::ALL
        .iter()
        .map(|action| HotkeyBinding {
            action: store_to_ipc_action(*action),
            chord: table
                .get(action)
                .and_then(|chord| *chord)
                .map(|combo| combo.to_config_string()),
        })
        .collect()
}

/// IPC 请求 → 已保存目标表：重复动作先拒绝，缺失动作即解绑（IC-3）。
/// 任何拒绝都在此处产生，调用方不得在拒绝后碰系统或写库。
pub fn ipc_request_to_saved_table(
    request: &SetHotkeyBindingsRequest,
) -> Result<StoredHotkeyTable, IpcError> {
    request.validate()?;
    let mut table: StoredHotkeyTable = StoreAction::ALL.into_iter().map(|a| (a, None)).collect();
    let mut parsed: BindingTable = BTreeMap::new();
    for binding in &request.bindings {
        let Some(chord) = &binding.chord else {
            continue;
        };
        let combo = HotkeyCombo::parse_persistent(chord).map_err(|error| {
            IpcError::hotkey_invalid_chord(binding.action, chord, hotkey_error_code(&error))
        })?;
        let action = ipc_to_store_action(binding.action);
        table.insert(action, Some(combo));
        parsed.insert(action.as_str().to_owned(), combo);
    }
    let report = find_conflicts(&parsed, RESERVED_COMBOS);
    if !report.internal_duplicates.is_empty() {
        let groups = report
            .internal_duplicates
            .iter()
            .filter_map(|group| {
                let actions: Vec<IpcHotkeyAction> = group
                    .actions
                    .iter()
                    .filter_map(|name| ipc_action_from_name(name))
                    .collect();
                (!actions.is_empty()).then(|| HotkeyDuplicateGroup {
                    chord: group.combo.to_config_string(),
                    actions,
                })
            })
            .collect();
        return Err(IpcError::hotkey_target_duplicates(groups));
    }
    if !report.reserved.is_empty() {
        let hits = report
            .reserved
            .iter()
            .filter_map(|hit| {
                ipc_action_from_name(&hit.action).map(|action| HotkeyReservedHit {
                    action,
                    chord: hit.combo.to_config_string(),
                })
            })
            .collect();
        return Err(IpcError::hotkey_target_reserved(hits));
    }
    Ok(table)
}

/// 基础运行时的启动子表。普通模式要等托盘就绪后才在组线程注册。
pub fn active_binding_table(saved: &StoredHotkeyTable, mode: LaunchMode) -> BindingTable {
    binding_subset(saved, &mode.active_hotkey_actions())
}

/// 仅提取当前已装配的动作。缺失或解绑时不能回落到默认键。
pub(super) fn binding_subset(saved: &StoredHotkeyTable, actions: &[StoreAction]) -> BindingTable {
    let mut table = BTreeMap::new();
    for action in actions {
        if let Some(combo) = saved.get(action).and_then(|chord| *chord) {
            table.insert(action.as_str().to_owned(), combo);
        }
    }
    table
}
