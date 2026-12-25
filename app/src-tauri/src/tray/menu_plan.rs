//! 托盘菜单装配（#170）：装配计划、双维度 tooltip 与菜单构建。
//! 纯计划逻辑与 Tauri 菜单构造同文件，托盘宿主（显隐/派发）留在 tray/mod.rs。

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem};
use wm_core::tray::{TrayMenuAction, TrayPresentation};

/// 「自动适配新窗口」勾选项 id（#170）：仅授权时露面，M1 菜单项 id 不变。
pub const MENU_ID_AUTO_FIT: &str = "toggle_auto_fit";
/// 「首次摆放体验（本次）」勾选项 id（#352）：仅授权且主开关存在时露面，零 IPC 契约变更。
pub const MENU_ID_FIRST_PLACEMENT: &str = "toggle_first_placement";
pub(crate) const MENU_ID_RETRY_DISABLE: &str = "retry_disable_auto_fit";
/// 「自动适配新窗口」文案（勾选态由 CheckMenuItem 呈现）。
pub const LABEL_AUTO_FIT: &str = "自动适配新窗口";
/// 「首次摆放体验（本次）」文案（会话态 opt-in，重启回默认关闭）。
pub const LABEL_FIRST_PLACEMENT: &str = "首次摆放体验（本次）";

/// 托盘事件派发目标（纯映射）：id 字符串到动作的唯一判定点，单测直接锁定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayDispatch {
    /// 自动适配勾选切换（仅授权时菜单露面）。
    AutoFitToggle,
    /// 首次摆放体验（本次）勾选切换（仅授权时菜单露面）。
    FirstPlacementToggle,
    RetryDisable,
    /// 验收模式撤销上一步。
    UndoLast,
    /// 暂停/恢复切换。
    TogglePause,
    /// 打开适窗主窗口（主线程建窗并聚焦）。
    OpenMain,
    /// 退出（经退出收敛门）。
    Quit,
    /// 未知 id：忽略，绝不猜测默认动作。
    Ignore,
}

/// 由菜单事件 id 得到派发目标：自动适配项优先于 wm-core 动作表判定。
pub(crate) fn tray_dispatch_for_id(event_id: &str) -> TrayDispatch {
    if event_id == MENU_ID_AUTO_FIT {
        return TrayDispatch::AutoFitToggle;
    }
    if event_id == MENU_ID_FIRST_PLACEMENT {
        return TrayDispatch::FirstPlacementToggle;
    }
    if event_id == MENU_ID_RETRY_DISABLE {
        return TrayDispatch::RetryDisable;
    }
    match TrayMenuAction::from_id(event_id) {
        Some(TrayMenuAction::UndoLast) => TrayDispatch::UndoLast,
        Some(TrayMenuAction::TogglePause) => TrayDispatch::TogglePause,
        Some(TrayMenuAction::OpenMain) => TrayDispatch::OpenMain,
        Some(TrayMenuAction::Quit) => TrayDispatch::Quit,
        None => TrayDispatch::Ignore,
    }
}

/// 菜单装配计划项：勾选项插在「撤销」之后、「暂停」之前，两维度互不覆盖。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayMenuPlanItem {
    /// 自动适配勾选项（仅授权时出现，checked 是开关原始态）。
    AutoFit { checked: bool },
    /// 首次摆放体验（本次）勾选项（仅授权且非重试关闭时出现）。
    FirstPlacement { checked: bool, enabled: bool },
    /// M1 既有项（顺序/文案/可用性原样透传）。
    Base {
        action: TrayMenuAction,
        label: &'static str,
        enabled: bool,
    },
}

/// 由呈现 + 自动适配勾选态生成装配顺序（未授权 None 则与 M1 一字不差）。
pub(crate) fn tray_menu_plan(
    presentation: &TrayPresentation,
    auto_fit_checked: Option<bool>,
    first_placement_checked: Option<bool>,
) -> Vec<TrayMenuPlanItem> {
    let mut plan: Vec<TrayMenuPlanItem> = presentation
        .items
        .iter()
        .map(|item| TrayMenuPlanItem::Base {
            action: item.action,
            label: item.label,
            enabled: item.enabled,
        })
        .collect();
    if let Some(checked) = auto_fit_checked {
        let insert_at = match plan.first() {
            Some(TrayMenuPlanItem::Base {
                action: TrayMenuAction::UndoLast,
                ..
            }) => 1,
            _ => 0,
        };
        plan.insert(insert_at, TrayMenuPlanItem::AutoFit { checked });
        if let Some(fp_checked) = first_placement_checked {
            plan.insert(
                insert_at + 1,
                TrayMenuPlanItem::FirstPlacement {
                    checked: fp_checked,
                    enabled: checked,
                },
            );
        }
    }
    plan
}

/// 双维度 tooltip（#170/#352）：授权时同写开关与暂停，开启首次摆放时注明。
pub(crate) fn tray_tooltip(
    presentation: &TrayPresentation,
    auto_fit_checked: Option<bool>,
    first_placement_checked: Option<bool>,
) -> String {
    let Some(switch) = auto_fit_checked else {
        return presentation.tooltip.to_owned();
    };
    let switch_text = if switch { "开" } else { "关" };
    if presentation.is_effectively_paused() {
        format!("自适应窗口管理器（自动适配：{switch_text}，已暂停）")
    } else if switch && first_placement_checked == Some(true) {
        "自适应窗口管理器（自动适配：开，首次摆放体验）".to_owned()
    } else {
        format!("自适应窗口管理器（自动适配：{switch_text}）")
    }
}

/// 构建动态托盘菜单：严格按装配计划生成。
///
/// 不生成任何灰色占位项或「一键适配」入口——显隐已由
/// `wm_core::tray::build_tray_presentation` 与本层计划的共同不变量保证。
pub(crate) fn build_tray_menu(
    handle: &tauri::AppHandle<tauri::Wry>,
    presentation: &TrayPresentation,
    auto_fit_checked: Option<bool>,
    first_placement_checked: Option<bool>,
    retry_disable: bool,
) -> Result<Menu<tauri::Wry>, tauri::Error> {
    let plan = tray_menu_plan(
        presentation,
        auto_fit_checked,
        (!retry_disable)
            .then_some(first_placement_checked)
            .flatten(),
    );
    let mut items: Vec<Box<dyn IsMenuItem<tauri::Wry>>> = Vec::with_capacity(plan.len());
    for entry in &plan {
        match entry {
            TrayMenuPlanItem::AutoFit { .. } if retry_disable => {
                items.push(Box::new(MenuItem::with_id(
                    handle,
                    MENU_ID_RETRY_DISABLE,
                    "自动适配仅本次关闭，点此重试保存",
                    true,
                    None::<&str>,
                )?));
            }
            TrayMenuPlanItem::AutoFit { checked } => {
                items.push(Box::new(CheckMenuItem::with_id(
                    handle,
                    MENU_ID_AUTO_FIT,
                    LABEL_AUTO_FIT,
                    true,
                    *checked,
                    None::<&str>,
                )?));
            }
            TrayMenuPlanItem::FirstPlacement { checked, enabled } => {
                items.push(Box::new(CheckMenuItem::with_id(
                    handle,
                    MENU_ID_FIRST_PLACEMENT,
                    LABEL_FIRST_PLACEMENT,
                    *enabled,
                    *checked,
                    None::<&str>,
                )?));
            }
            TrayMenuPlanItem::Base {
                action,
                label,
                enabled,
            } => {
                items.push(Box::new(MenuItem::with_id(
                    handle,
                    action.id(),
                    *label,
                    *enabled,
                    None::<&str>,
                )?));
            }
        }
    }
    let refs: Vec<&dyn IsMenuItem<tauri::Wry>> = items
        .iter()
        .map(|item| item.as_ref() as &dyn IsMenuItem<tauri::Wry>)
        .collect();
    Menu::with_items(handle, &refs)
}
