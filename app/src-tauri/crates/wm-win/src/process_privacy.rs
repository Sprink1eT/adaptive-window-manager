//! 隐私应用的进程名只读查询与 Fail-Closed 判定。
//!
//! 完整进程路径绝不离开 `native`：底层立刻剥成小写 basename，
//! 公开类型、日志与 `Debug` 里只可能出现这个 basename。
//! 查询任何一步失败（含身份漂移）都判 `RefusedUnverifiable`，绝不放行。

mod native;
#[cfg(test)]
mod tests;

use native::Win32Privacy;
use windows::Win32::Foundation::HWND;

use crate::window_snapshot::WindowIdentity;

/// 内置兜底隐私名单（小写 basename）：用户配置之外也必须拦住。
pub const BUILTIN_LOCAL_ONLY_APPS: [&str; 2] = ["wechat.exe", "weixin.exe"];

/// 一次进程名查询的结构化结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessNameQuery {
    /// 已核实进程的可执行 basename（小写）——绝不含目录。
    Resolved { executable_name: String },
    /// 进程已消失（窗口已关闭），无法确认身份。
    ProcessGone,
    /// 打开进程被拒（如高权限进程），无法确认是否为隐私应用。
    AccessDenied { last_error: u32 },
    /// 其他平台失败，带 API 名与错误码（错误码可为 0 表示无码失败）。
    QueryFailed { api: &'static str, last_error: u32 },
}

/// 隐私检查结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyCheckVerdict {
    /// 已确认不是隐私应用，可以继续走提权预检等后续步骤。
    Allowed,
    /// 命中隐私名单，跳过本窗（不截图、不动窗）。
    SkippedPrivacyApp,
    /// 无法确认（查询失败/拒访/进程消失）：Fail-Closed，拒绝动窗。
    RefusedUnverifiable { reason_code: &'static str },
}

impl PrivacyCheckVerdict {
    /// 稳定码（`^[a-z0-9_]{1,48}$`），供日志与上层透传。
    pub fn reason_code(&self) -> &'static str {
        match self {
            PrivacyCheckVerdict::Allowed => "allowed",
            PrivacyCheckVerdict::SkippedPrivacyApp => "skipped_privacy_app",
            PrivacyCheckVerdict::RefusedUnverifiable { reason_code } => reason_code,
        }
    }
}

/// 从路径剥出小写 basename。
///
/// 分隔符同时认 `\` 与 `/`；末尾是分隔符、空串或纯空白都判无结果。
/// 只做大小写折叠与切片，不触碰文件系统。
pub fn extract_lowercase_basename(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let basename = trimmed.rsplit(['\\', '/']).next()?;
    if basename.is_empty() {
        return None;
    }
    Some(basename.to_lowercase())
}

/// 归并查询结论与名单：命中（含内置兜底）跳过，查不到一律拒绝。
///
/// `local_only_apps` 里既可写纯 basename 也可误写完整路径，比较前
/// 同样剥 basename 并折叠大小写，避免配置写法差异绕过拦截。
pub fn evaluate_privacy_check(
    query: &ProcessNameQuery,
    local_only_apps: &[String],
) -> PrivacyCheckVerdict {
    let executable_name = match query {
        // 即便调用方（或测试）直接塞进完整路径，这里也只认 basename。
        ProcessNameQuery::Resolved { executable_name } => {
            match extract_lowercase_basename(executable_name) {
                Some(name) => name,
                None => {
                    return PrivacyCheckVerdict::RefusedUnverifiable {
                        reason_code: "invalid_process_name",
                    };
                }
            }
        }
        ProcessNameQuery::ProcessGone => {
            return PrivacyCheckVerdict::RefusedUnverifiable {
                reason_code: "process_gone",
            };
        }
        ProcessNameQuery::AccessDenied { .. } => {
            return PrivacyCheckVerdict::RefusedUnverifiable {
                reason_code: "access_denied",
            };
        }
        ProcessNameQuery::QueryFailed { .. } => {
            return PrivacyCheckVerdict::RefusedUnverifiable {
                reason_code: "query_failed",
            };
        }
    };
    let is_local_only = BUILTIN_LOCAL_ONLY_APPS
        .iter()
        .any(|builtin| *builtin == executable_name)
        || local_only_apps
            .iter()
            .any(|app| extract_lowercase_basename(app).is_some_and(|name| name == executable_name));
    if is_local_only {
        PrivacyCheckVerdict::SkippedPrivacyApp
    } else {
        PrivacyCheckVerdict::Allowed
    }
}

/// 查询需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait PrivacyApi {
    fn verify_identity(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<(), crate::window_snapshot::SnapshotError>;
    /// 按已核实身份的 PID 只读查全路径并在内部剥成小写 basename。
    fn query_basename(&self, pid: u32) -> ProcessNameQuery;
}

/// 按已核实身份查窗口所属进程的 basename。
///
/// 前后各复核一次身份（防 PID 在查询期间被复用的误判）；
/// 复核失败一律降级为不可验证，由判定层 Fail-Closed。
pub fn query_window_process_name(hwnd: HWND, identity: &WindowIdentity) -> ProcessNameQuery {
    query_with_api(&Win32Privacy, hwnd, identity)
}

#[cfg(feature = "observation-replay")]
pub(crate) fn query_pinned_process_privacy(
    process: windows::Win32::Foundation::HANDLE,
    local_only_apps: &[String],
) -> PrivacyCheckVerdict {
    evaluate_privacy_check(&native::query_full_image_name(process), local_only_apps)
}

fn query_with_api(
    api: &impl PrivacyApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> ProcessNameQuery {
    if let Err(error) = api.verify_identity(hwnd, identity) {
        return map_verify_error(error);
    }
    let result = api.query_basename(identity.pid());
    // 只有拿到名字才值得复核：名字可能来自刚被复用的 PID，必须靠身份收口。
    // 查询已失败时再复核只会遮住原始失败原因，结论同样是拒绝动窗。
    if matches!(result, ProcessNameQuery::Resolved { .. }) {
        if let Err(error) = api.verify_identity(hwnd, identity) {
            return map_verify_error(error);
        }
    }
    result
}

fn map_verify_error(error: crate::window_snapshot::SnapshotError) -> ProcessNameQuery {
    use crate::window_snapshot::SnapshotError;
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
    match error {
        SnapshotError::WindowGone => ProcessNameQuery::ProcessGone,
        SnapshotError::AccessDenied { api } => ProcessNameQuery::QueryFailed {
            api,
            last_error: ERROR_ACCESS_DENIED.0,
        },
        SnapshotError::ApiFailure { api, hresult } => ProcessNameQuery::QueryFailed {
            api,
            last_error: hresult as u32,
        },
        _ => ProcessNameQuery::QueryFailed {
            api: "VerifyWindowIdentity",
            last_error: 0,
        },
    }
}
