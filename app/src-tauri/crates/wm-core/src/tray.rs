//! 托盘菜单呈现与退出收敛的纯逻辑（任务 84b）。
//!
//! M1 托盘只放实际可用功能项：不生成灰色占位项，也不生成「一键适配」
//! 入口（点击托盘会把焦点切往任务栏，容易误动错误前台窗）。本模块只
//! 根据运行期输入决定菜单、tooltip 与图标，不碰任何平台 API，真实
//! 托盘接线留给后续集成任务。

/// 活跃态 tooltip，与现有空壳托盘文案保持一致。
pub const TOOLTIP_ACTIVE: &str = "自适应窗口管理器";
/// 有效暂停态 tooltip（仅存在可暂停功能且已暂停时使用）。
pub const TOOLTIP_PAUSED: &str = "自适应窗口管理器（已暂停）";

/// 「撤销上一步」菜单项 id（仅显式验收模式下出现，见 [`build_tray_presentation`]）。
pub const MENU_ID_UNDO: &str = "undo_last";
/// 「暂停 / 恢复」菜单项 id（仅存在可暂停功能时出现）。
pub const MENU_ID_TOGGLE_PAUSE: &str = "toggle_pause";
/// 「打开适窗」菜单项 id（#170 补充）：在主线程创建并显示聚焦主窗口。
pub const MENU_ID_OPEN_MAIN: &str = "open_main";
/// 「退出」菜单项 id，与绑定层菜单事件比对的字符串保持一致。
pub const MENU_ID_QUIT: &str = "quit";

/// 「撤销上一步」文案。
pub const LABEL_UNDO: &str = "撤销上一步";
/// 未暂停时「暂停」文案。
pub const LABEL_PAUSE: &str = "暂停";
/// 已暂停时「恢复」文案。
pub const LABEL_RESUME: &str = "恢复";
/// 「打开适窗」文案（ADR 0010 M3a 托盘菜单第三项）。
pub const LABEL_OPEN_MAIN: &str = "打开适窗";
/// 「退出」文案。
pub const LABEL_QUIT: &str = "退出";

/// 启动模式：普通启动与显式验收演示的菜单能力不同。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayLaunchMode {
    /// 普通启动：从不出现「撤销上一步」。
    Normal,
    /// 显式验收模式：存在可撤销记录时才出现「撤销上一步」。
    AcceptanceDemo,
}

/// 托盘图标态：绑定层据此选择活跃图标或复用的暂停态设计。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayIconKind {
    /// 活跃态图标。
    Active,
    /// 暂停态图标（只在有效暂停态出现）。
    Paused,
}

/// 托盘菜单动作：id 是绑定层与纯逻辑之间传递动作的稳定字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayMenuAction {
    /// 撤销上一步（仅验收模式且可撤销时生成）。
    UndoLast,
    /// 暂停 / 恢复切换（仅存在可暂停功能时生成）。
    TogglePause,
    /// 打开适窗主窗口（始终生成，位于退出之前；#170 补充，与失败提示共用开窗逻辑）。
    OpenMain,
    /// 退出（始终生成且位于末项）。
    Quit,
}

impl TrayMenuAction {
    /// 动作的稳定菜单 id。
    pub const fn id(&self) -> &'static str {
        match self {
            Self::UndoLast => MENU_ID_UNDO,
            Self::TogglePause => MENU_ID_TOGGLE_PAUSE,
            Self::OpenMain => MENU_ID_OPEN_MAIN,
            Self::Quit => MENU_ID_QUIT,
        }
    }

    /// 由菜单 id 反查动作；未知 id 返回 `None`（不猜测、不默认退出）。
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            MENU_ID_UNDO => Some(Self::UndoLast),
            MENU_ID_TOGGLE_PAUSE => Some(Self::TogglePause),
            MENU_ID_OPEN_MAIN => Some(Self::OpenMain),
            MENU_ID_QUIT => Some(Self::Quit),
            _ => None,
        }
    }
}

/// 一项已生成的托盘菜单：本阶段生成项全部可用（`enabled == true`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrayMenuItem {
    /// 菜单动作（也是菜单 id 的来源）。
    pub action: TrayMenuAction,
    /// 显示文案（暂停项随暂停态在「暂停」/「恢复」间切换）。
    pub label: &'static str,
    /// 是否可用；本模块不生成禁用占位项，故生成项恒为 `true`。
    pub enabled: bool,
}

/// 生成托盘呈现所需的运行期输入（绑定层如实喂入，不在此做系统查询）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrayRuntimeInputs {
    /// 启动模式：决定「撤销上一步」是否可能出现。
    pub mode: TrayLaunchMode,
    /// 当前是否存在可暂停功能（如活跃热键分发）。
    pub has_pauseable_feature: bool,
    /// 请求的暂停标志；无可暂停功能时会被有效暂停判定纠正（见下）。
    pub paused: bool,
    /// 当前是否存在可撤销记录（仅验收模式下影响菜单）。
    pub can_undo: bool,
}

impl TrayRuntimeInputs {
    /// 有效暂停态：只有存在可暂停功能时 `paused` 才有意义。
    ///
    /// 无可暂停功能却传 `paused == true` 时若照单呈现，会出现「图标显示
    /// 已暂停却没有任何恢复按钮」的撕裂态，所以这里强制纠正为活跃态。
    pub const fn effective_paused(&self) -> bool {
        self.has_pauseable_feature && self.paused
    }
}

/// 根据运行期输入算出的托盘呈现：菜单项顺序固定为
/// 撤销（可选）→ 暂停/恢复（可选）→ 打开适窗 → 退出（必在末项）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPresentation {
    /// 托盘 tooltip：仅有效暂停态为暂停文案，其余为默认文案。
    pub tooltip: &'static str,
    /// 托盘图标态：仅有效暂停态为暂停图标。
    pub icon: TrayIconKind,
    /// 菜单项列表：全部 `enabled == true`，末项恒为退出。
    pub items: Vec<TrayMenuItem>,
}

impl TrayPresentation {
    /// 是否处于有效暂停态呈现（以图标态为准，两者由同一判定生成）。
    pub const fn is_effectively_paused(&self) -> bool {
        matches!(self.icon, TrayIconKind::Paused)
    }
}

/// 由运行期输入构建托盘呈现，严格不变量见模块文档与任务 84 第 2 节：
/// 只放可用项、撤销仅验收模式且可撤销、暂停按钮仅有可暂停功能时出现、
/// 打开适窗恒在退出之前、退出恒在末项、无可暂停功能时永不呈现暂停态。
pub fn build_tray_presentation(inputs: TrayRuntimeInputs) -> TrayPresentation {
    let effective_paused = inputs.effective_paused();
    TrayPresentation {
        tooltip: if effective_paused {
            TOOLTIP_PAUSED
        } else {
            TOOLTIP_ACTIVE
        },
        icon: if effective_paused {
            TrayIconKind::Paused
        } else {
            TrayIconKind::Active
        },
        items: tray_items(inputs),
    }
}

/// 按固定顺序生成菜单项：撤销（可选）→ 暂停/恢复（可选）→ 打开适窗 → 退出（末项）。
fn tray_items(inputs: TrayRuntimeInputs) -> Vec<TrayMenuItem> {
    let mut items = Vec::new();
    // 撤销只在显式验收模式下露面：普通启动即使误传 can_undo 也不显示，
    // 且可撤销时排首位，方便验收时一眼定位。
    if matches!(inputs.mode, TrayLaunchMode::AcceptanceDemo) && inputs.can_undo {
        items.push(TrayMenuItem {
            action: TrayMenuAction::UndoLast,
            label: LABEL_UNDO,
            enabled: true,
        });
    }
    // 暂停项仅在真的有可暂停功能时存在；文案随暂停标志切换，保证
    // 暂停态下菜单里一定有能返回的「恢复」。
    if inputs.has_pauseable_feature {
        items.push(TrayMenuItem {
            action: TrayMenuAction::TogglePause,
            label: if inputs.paused {
                LABEL_RESUME
            } else {
                LABEL_PAUSE
            },
            enabled: true,
        });
    }
    // 打开适窗是让用户主动回到主窗口的唯一托盘入口（ADR 0010）：始终生成、
    // 始终可用、紧邻退出之前；主窗口仍由配置保持默认隐藏，点击才显示聚焦。
    items.push(TrayMenuItem {
        action: TrayMenuAction::OpenMain,
        label: LABEL_OPEN_MAIN,
        enabled: true,
    });
    // 退出是托盘唯一的兜底出口：始终存在、始终可用、始终末项。
    items.push(TrayMenuItem {
        action: TrayMenuAction::Quit,
        label: LABEL_QUIT,
        enabled: true,
    });
    items
}

/// 触发退出的来源：用户主动退出与失败退出共用一次收敛判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExitTrigger {
    /// 用户从托盘菜单点击退出（正常退出，退出码 0）。
    TrayMenu,
    /// 托盘注册确认超时（失败退出，退出码 1）。
    TrayRegistrationTimeout,
    /// 托盘初始化失败（失败退出，退出码 1）。
    TrayInitFailed,
}

impl ExitTrigger {
    /// 该触发源对应的退出码：只有用户主动退出为 0，其余失败路径为 1。
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::TrayMenu => 0,
            Self::TrayRegistrationTimeout | Self::TrayInitFailed => 1,
        }
    }
}

/// 退出收敛的判定结果：仅首次触发返回 `BeginExit`，后续均为已在退出。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExitDecision {
    /// 首次触发：调用方按此退出码执行一次有序清理并退出。
    BeginExit {
        /// 已锁定的退出码（后续触发不得篡改）。
        exit_code: i32,
    },
    /// 已有触发先行：本次不再触发清理，也不改动已锁定的退出码。
    AlreadyExiting,
}

/// 防重入退出收敛状态机（纯逻辑，不执行任何清理动作）。
///
/// 背景：用户点击退出与后台注册超时可能并发到达。首次触发锁定退出码
/// 并返回 `BeginExit`；此后任何重入（重复点击、超时晚到）只返回
/// `AlreadyExiting`，这样用户主动退出的 0 不会被晚到的失败路径改成 1，
/// 清理也只会执行一次。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExitCoordinator {
    /// 已锁定的退出码；`None` 表示尚未触发退出。
    exit_code: Option<i32>,
}

/// 任务 84 原文对同一状态机的称谓别名（与 [`ExitCoordinator`] 是同一类型）。
pub type TrayLifecycleState = ExitCoordinator;

impl ExitCoordinator {
    /// 新建收敛器，尚未触发退出。
    pub const fn new() -> Self {
        Self { exit_code: None }
    }

    /// 喂入一次退出触发：仅首次返回 `BeginExit` 并锁定退出码，
    /// 后续触发返回 `AlreadyExiting` 且绝不篡改已锁定的退出码。
    pub fn request_exit(&mut self, trigger: ExitTrigger) -> ExitDecision {
        if self.exit_code.is_some() {
            return ExitDecision::AlreadyExiting;
        }
        let exit_code = trigger.exit_code();
        self.exit_code = Some(exit_code);
        ExitDecision::BeginExit { exit_code }
    }

    /// 是否已有触发进入退出（即已返回过 `BeginExit`）。
    pub const fn is_exiting(&self) -> bool {
        self.exit_code.is_some()
    }

    /// 已锁定的退出码；尚未触发退出时为 `None`。
    pub const fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }
}
