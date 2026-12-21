//! 托盘菜单装配（#170）：装配计划、双维度 tooltip 与菜单构建。
//! 纯计划逻辑与 Tauri 菜单构造同文件，托盘宿主（显隐/派发）留在 tray/mod.rs。

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem};
use wm_core::tray::{TrayMenuAction, TrayPresentation};

/// 「自动适配新窗口」勾选项 id（#170）：仅授权时露面，M1 菜单项 id 不变。
pub const MENU_ID_AUTO_FIT: &str = "toggle_auto_fit";
pub(crate) const MENU_ID_RETRY_DISABLE: &str = "retry_disable_auto_fit";
/// 「自动适配新窗口」文案（勾选态由 CheckMenuItem 呈现）。
pub const LABEL_AUTO_FIT: &str = "自动适配新窗口";

/// 菜单装配计划项：勾选项插在「撤销」之后、「暂停」之前，两维度互不覆盖。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayMenuPlanItem {
    /// 自动适配勾选项（仅授权时出现，checked 是开关原始态）。
    AutoFit { checked: bool },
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
    }
    plan
}

/// 双维度 tooltip（#170）：授权时同写开关与暂停，未授权回落 M1 文案。
pub(crate) fn tray_tooltip(
    presentation: &TrayPresentation,
    auto_fit_checked: Option<bool>,
) -> String {
    let Some(switch) = auto_fit_checked else {
        return presentation.tooltip.to_owned();
    };
    let switch_text = if switch { "开" } else { "关" };
    if presentation.is_effectively_paused() {
        format!("自适应窗口管理器（自动适配：{switch_text}，已暂停）")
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
    retry_disable: bool,
) -> Result<Menu<tauri::Wry>, tauri::Error> {
    let plan = tray_menu_plan(presentation, auto_fit_checked);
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
