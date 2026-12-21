//! 提权窗口检测的平台层：读目标进程令牌的完整性级别与 UIAccess，再纯比较。
//!
//! 为什么不照搬旧版的 `TokenElevation` 布尔：UIPI 真正拦截写入的依据是
//! 完整性级别与 UIAccess，旧版在本进程已提权时直接放行一切，会漏掉
//! High 面对 System、Low 面对 Medium、同级 UIAccess 差异三种情况。
//! 这里精确读两边令牌后用 `wm_core::elevation::is_uipi_blocked` 判定。
//!
//! 公开类型、错误与日志里绝不出现原始 PID、HWND 或标题：`ElevationCheck`
//! 只携带权限快照或 API 名与错误码，PID 只在本模块与已复核身份之间流转。

mod native;
#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use native::Win32Elevation;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, HWND};
use wm_core::elevation::{is_uipi_blocked, ProcessPrivilege};

use crate::window_snapshot::{verify_window_identity, WindowIdentity};

/// 一次令牌查询的平台失败：API 名加该调用紧后的 Win32 错误码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElevationQueryError {
    pub api: &'static str,
    pub last_error: u32,
}

/// 目标进程权限的查询结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElevationCheck {
    /// 目标权限不高于本进程，未被 UIPI 拦截。
    Writable,
    /// 精确读到两边令牌权限，确认受 UIPI 拦截。
    BlockedByUipi {
        self_privilege: ProcessPrivilege,
        target_privilege: ProcessPrivilege,
    },
    /// 打开目标进程或令牌被拒绝访问（典型为高权限/System/PPL 进程），保守按提权拦截。
    AccessDenied { api: &'static str, last_error: u32 },
    /// 目标进程已退出或 PID 为 0（窗口已消失），绝不误报为提权窗口。
    ProcessGone,
    /// 其他平台查询错误（如读取本进程令牌失败或其他系统错误码）。
    QueryFailed { api: &'static str, last_error: u32 },
}

impl ElevationCheck {
    /// 是否确认或保守归类为提权/UIPI 拦截（仅 BlockedByUipi 与 AccessDenied 为 true）。
    pub const fn is_elevated_block(&self) -> bool {
        match self {
            ElevationCheck::BlockedByUipi { .. } | ElevationCheck::AccessDenied { .. } => true,
            ElevationCheck::Writable
            | ElevationCheck::ProcessGone
            | ElevationCheck::QueryFailed { .. } => false,
        }
    }
}

/// 本进程权限缓存：只缓存成功结果，查询失败不写脏值（见 `self_privilege_with`）。
static SELF_PRIVILEGE_CACHE: OnceLock<ProcessPrivilege> = OnceLock::new();

/// 已打开的目标进程句柄不透明值；真实关闭由平台层 `close_process` 负责。
struct OpenedProcess(u64);

/// 提权查询需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
trait ElevationApi {
    fn self_privilege_raw(&self) -> Result<ProcessPrivilege, ElevationQueryError>;
    fn open_process(&self, pid: u32) -> Result<OpenedProcess, ElevationQueryError>;
    fn privilege_of_opened(
        &self,
        opened: &OpenedProcess,
    ) -> Result<ProcessPrivilege, ElevationQueryError>;
    fn close_process(&self, opened: &OpenedProcess);
    fn window_pid(&self, hwnd: HWND) -> u32;
}

/// 本进程权限：成功后缓存（进程生命周期内不变），失败返回 `Err` 且不缓存。
pub fn self_process_privilege() -> Result<ProcessPrivilege, ElevationQueryError> {
    self_privilege_with(&Win32Elevation, &SELF_PRIVILEGE_CACHE)
}

/// 按 PID 查目标进程是否被 UIPI 拦截；不暴露 PID，只回结构化结论。
pub fn check_process_elevation(pid: u32) -> ElevationCheck {
    check_process_with(&Win32Elevation, pid, &SELF_PRIVILEGE_CACHE)
}

/// 按窗口查所属进程是否被 UIPI 拦截；取不到 PID 视为进程已消失。
pub fn check_window_elevation(hwnd: HWND) -> ElevationCheck {
    check_window_with(&Win32Elevation, hwnd, &SELF_PRIVILEGE_CACHE)
}

/// 先复核窗口身份仍与令牌相符，再按令牌内的 PID 查提权。
///
/// 复核失败原样上带 `SnapshotError`（如窗口已消失为 `WindowGone`），
/// 不把已消失误报成提权；复核通过后令牌 PID 可信，才进入进程查询。
pub fn check_identity_elevation(
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<ElevationCheck, crate::window_snapshot::SnapshotError> {
    verify_window_identity(hwnd, identity)?;
    Ok(check_process_elevation(identity.pid()))
}

fn self_privilege_with(
    api: &impl ElevationApi,
    cache: &OnceLock<ProcessPrivilege>,
) -> Result<ProcessPrivilege, ElevationQueryError> {
    if let Some(cached) = cache.get() {
        return Ok(*cached);
    }
    // 失败不入缓存：偶发失败若被OnceLock永久记成脏值，后续所有提权判定都会错。
    let privilege = api.self_privilege_raw()?;
    let _ = cache.set(privilege);
    Ok(privilege)
}

fn check_process_with(
    api: &impl ElevationApi,
    pid: u32,
    cache: &OnceLock<ProcessPrivilege>,
) -> ElevationCheck {
    // PID 为 0 是「窗口已消失」的哨兵，不是提权信号，绝不能误报。
    if pid == 0 {
        return ElevationCheck::ProcessGone;
    }
    let self_privilege = match self_privilege_with(api, cache) {
        Ok(privilege) => privilege,
        // 读不到本进程令牌时无法比对，按查询失败上带，绝不静默按未提权放行。
        Err(error) => {
            return ElevationCheck::QueryFailed {
                api: error.api,
                last_error: error.last_error,
            };
        }
    };
    match target_privilege(api, pid) {
        Ok(target_privilege) if is_uipi_blocked(self_privilege, target_privilege) => {
            ElevationCheck::BlockedByUipi {
                self_privilege,
                target_privilege,
            }
        }
        Ok(_) => ElevationCheck::Writable,
        Err(error) => error,
    }
}

fn target_privilege(api: &impl ElevationApi, pid: u32) -> Result<ProcessPrivilege, ElevationCheck> {
    let opened = api.open_process(pid).map_err(map_open_error)?;
    let result = api.privilege_of_opened(&opened);
    api.close_process(&opened);
    result.map_err(map_token_error)
}

/// 选择模式还要排除绝对提权，不能因适窗自身也提权而放行同级高权限窗口。
pub(crate) fn selection_blocked(identity: &WindowIdentity) -> Option<bool> {
    verify_window_identity(identity.hwnd(), identity).ok()?;
    selection_blocked_with(&Win32Elevation, identity.pid(), &SELF_PRIVILEGE_CACHE)
}

fn selection_blocked_with(
    api: &impl ElevationApi,
    pid: u32,
    cache: &OnceLock<ProcessPrivilege>,
) -> Option<bool> {
    let host = self_privilege_with(api, cache).ok()?;
    match target_privilege(api, pid) {
        Ok(target) => Some(
            target.integrity >= wm_core::elevation::IntegrityLevel::HIGH
                || is_uipi_blocked(host, target),
        ),
        Err(ElevationCheck::AccessDenied { .. }) => Some(true),
        Err(_) => None,
    }
}

fn check_window_with(
    api: &impl ElevationApi,
    hwnd: HWND,
    cache: &OnceLock<ProcessPrivilege>,
) -> ElevationCheck {
    // 取不到 PID 只能说明窗口已没了或句柄无效，归进程已消失而非提权拦截。
    let pid = api.window_pid(hwnd);
    if pid == 0 {
        return ElevationCheck::ProcessGone;
    }
    check_process_with(api, pid, cache)
}

fn map_open_error(error: ElevationQueryError) -> ElevationCheck {
    match error.last_error {
        code if code == ERROR_ACCESS_DENIED.0 => ElevationCheck::AccessDenied {
            api: error.api,
            last_error: error.last_error,
        },
        code if code == ERROR_INVALID_PARAMETER.0 => ElevationCheck::ProcessGone,
        _ => ElevationCheck::QueryFailed {
            api: error.api,
            last_error: error.last_error,
        },
    }
}

fn map_token_error(error: ElevationQueryError) -> ElevationCheck {
    if error.last_error == ERROR_ACCESS_DENIED.0 {
        ElevationCheck::AccessDenied {
            api: error.api,
            last_error: error.last_error,
        }
    } else {
        ElevationCheck::QueryFailed {
            api: error.api,
            last_error: error.last_error,
        }
    }
}
