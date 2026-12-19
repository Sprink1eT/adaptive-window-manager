//! M3a 自动适配鉴权与脱敏映射（#170）：调用窗标签鉴权、授权矩阵、
//! 失败分类映射、逻辑尺寸换算与禁用字段拒收。形状真源在 ipc::auto_fit，
//! 本文件经其再导出保持单一引用面。

use super::auto_fit::{FailureCategory, FittedSize};
use super::error::IpcError;

/// 主窗口标签：开关状态与 UndoState 的唯一消费者。
pub const MAIN_WINDOW_LABEL: &str = "main";
/// 自动适配提示窗标签：提示事件与束缚命令的唯一消费者。
pub const AUTO_FIT_TOAST_LABEL: &str = "auto-fit-toast";

/// 调用窗鉴权：框架给出的调用方标签是唯一凭据（前端自报标签不算数）。
/// 未授权先于一切读状态，并回既有统一形状错误。
pub fn require_caller(caller_label: &str, allowed_label: &str) -> Result<(), IpcError> {
    if caller_label == allowed_label {
        Ok(())
    } else {
        Err(IpcError::invalid_argument("caller", "unauthorized_caller"))
    }
}

/// 授权动作（8 × 4 矩阵的动作轴）：每条命令与每个定向事件各一值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoFitAction {
    /// get_auto_fit_state 命令。
    GetAutoFitState,
    /// get_auto_fit_toast_state 命令。
    GetAutoFitToastState,
    /// undo_auto_fit_toast 命令。
    UndoAutoFitToast,
    /// set_auto_fit_toast_hold 命令。
    SetAutoFitToastHold,
    /// open_main_for_undo 命令。
    OpenMainForUndo,
    /// report_toast_surface_empty 命令。
    ReportToastSurfaceEmpty,
    /// dismiss_auto_fit_toast 命令（#214）。
    DismissAutoFitToast,
    /// renew_toast_surface_lease 命令（#214）。
    RenewToastSurfaceLease,
    /// ipc://auto-fit-state-changed 事件投递。
    AutoFitStateChangedEvent,
    /// ipc://auto-fit-toast-changed 事件投递。
    AutoFitToastChangedEvent,
}

impl AutoFitAction {
    /// 该动作唯一获准的调用窗/投递标签。
    pub const fn allowed_label(&self) -> &'static str {
        match self {
            Self::GetAutoFitState | Self::AutoFitStateChangedEvent => MAIN_WINDOW_LABEL,
            Self::GetAutoFitToastState
            | Self::UndoAutoFitToast
            | Self::SetAutoFitToastHold
            | Self::OpenMainForUndo
            | Self::ReportToastSurfaceEmpty
            | Self::DismissAutoFitToast
            | Self::RenewToastSurfaceLease
            | Self::AutoFitToastChangedEvent => AUTO_FIT_TOAST_LABEL,
        }
    }

    /// 该动作是否允许指定标签（矩阵测试与命令层共用同一判定）。
    pub fn allows(&self, caller_label: &str) -> bool {
        caller_label == self.allowed_label()
    }
}

/// 把物理像素尺寸按所属显示器 DPI 换算为逻辑像素；无 DPI 或非正尺寸省略整字段。
pub fn logical_fitted_size(
    physical_width: i32,
    physical_height: i32,
    dpi: Option<i32>,
) -> Option<FittedSize> {
    let dpi = dpi.filter(|value| *value > 0)? as i64;
    if physical_width <= 0 || physical_height <= 0 {
        return None;
    }
    let to_logical = |physical: i32| -> u64 {
        let logical = (i64::from(physical) * 96 + dpi / 2) / dpi;
        u64::try_from(logical.max(1)).unwrap_or(1)
    };
    Some(FittedSize {
        width: to_logical(physical_width),
        height: to_logical(physical_height),
    })
}

/// 契约映射表（样例 failure_category_mapping 逐项对拍，缺失/未识别一律 Unknown）：
/// state/identity/hidden/cloaked/api 类码在表内显式降级 Unknown，严禁归 MovedByUser；
/// 只有专属明确码 moved_by_user 才可归 MovedByUser。
pub fn failure_category_for_reason_code(reason_code: Option<&str>) -> FailureCategory {
    match reason_code {
        Some("window_gone" | "window_not_found" | "process_gone") => FailureCategory::WindowClosed,
        Some(
            "elevated_window"
            | "blocked_by_uipi"
            | "access_denied"
            | "snapshot_access_denied"
            | "permission_denied"
            | "restore_blocked",
        ) => FailureCategory::BlockedBySystem,
        Some("moved_by_user") => FailureCategory::MovedByUser,
        _ => FailureCategory::Unknown,
    }
}

/// 禁用字段清单（样例 forbidden_fields 锁定）：任意解析路径递归命中整件拒收，
/// fittedSize 内另由精确键集复核（见命令层）。非清单未知字段按 v1 加法规则忽略。
pub const FORBIDDEN_FIELDS: [&str; 38] = [
    "title",
    "windowTitle",
    "appName",
    "appId",
    "appPath",
    "path",
    "url",
    "hwnd",
    "pid",
    "processId",
    "handle",
    "windowId",
    "visibleBounds",
    "iconUrl",
    "iconPath",
    "previewRef",
    "screenshot",
    "screenshotPath",
    "uia",
    "keyContent",
    "contentText",
    "x",
    "y",
    "left",
    "top",
    "right",
    "bottom",
    "position",
    "origin",
    "bounds",
    "rect",
    "workArea",
    "screenSize",
    "monitorRect",
    "appKey",
    "undoState",
    "lastFailure",
    "reasonCode",
];

/// 递归拒收禁用字段；命中只报字段名（不回显值），供 M3a 请求在反序列化前调用。
pub fn reject_forbidden_fields(value: &serde_json::Value) -> Result<(), IpcError> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                if FORBIDDEN_FIELDS.contains(&key.as_str()) {
                    return Err(IpcError::invalid_argument(key, "forbidden_field"));
                }
                reject_forbidden_fields(item)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for item in items {
                reject_forbidden_fields(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
