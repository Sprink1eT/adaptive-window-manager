use super::{extract_lowercase_basename, PrivacyApi, ProcessNameQuery};
use crate::window_snapshot::{verify_window_identity, SnapshotError, WindowIdentity};
use windows::core::PWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER,
    ERROR_INVALID_PARAMETER, ERROR_SUCCESS, HANDLE, HWND,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

pub(super) struct Win32Privacy;

/// 进程句柄守卫：所有打开的句柄都经它关闭，杜绝泄漏。
struct ProcessHandle(HANDLE);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl PrivacyApi for Win32Privacy {
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn query_basename(&self, pid: u32) -> ProcessNameQuery {
        query_basename(pid)
    }
}

fn query_basename(pid: u32) -> ProcessNameQuery {
    if pid == 0 {
        return ProcessNameQuery::ProcessGone;
    }
    // 只申请受限查询权限：完整查询权限对受保护进程更易被拒，且超出所需。
    let handle = match unsafe {
        SetLastError(ERROR_SUCCESS);
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
    } {
        Ok(handle) => handle,
        Err(_) => return map_open_error(unsafe { GetLastError() }.0),
    };
    let _guard = ProcessHandle(handle);
    query_full_image_name(handle)
}

fn map_open_error(last_error: u32) -> ProcessNameQuery {
    if last_error == ERROR_ACCESS_DENIED.0 {
        ProcessNameQuery::AccessDenied { last_error }
    } else if last_error == ERROR_INVALID_PARAMETER.0 {
        // PID 已不存在归进程消失，不误报为查询失败遮住真实原因。
        ProcessNameQuery::ProcessGone
    } else {
        ProcessNameQuery::QueryFailed {
            api: "OpenProcess",
            last_error,
        }
    }
}

/// 读完整路径后立刻在本函数内剥成小写 basename 返回。
///
/// 完整路径只活在这个函数的栈缓冲与局部 `String` 里，绝不进入返回值、
/// 日志或 `Debug`；扩容上限沿用 Windows 路径常见上限量级，避免异常
/// 超长路径时无限分配。
pub(super) fn query_full_image_name(process: HANDLE) -> ProcessNameQuery {
    let mut capacity: usize = 260;
    loop {
        let mut buffer = vec![0u16; capacity];
        let mut size = capacity as u32;
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        };
        if result.is_ok() {
            let full_path = String::from_utf16_lossy(&buffer[..size as usize]);
            return match extract_lowercase_basename(&full_path) {
                Some(executable_name) => ProcessNameQuery::Resolved { executable_name },
                None => ProcessNameQuery::QueryFailed {
                    api: "QueryFullProcessImageNameW",
                    last_error: 0,
                },
            };
        }
        let last_error = unsafe { GetLastError() }.0;
        if last_error == ERROR_INSUFFICIENT_BUFFER.0 {
            if capacity >= 32_768 {
                return ProcessNameQuery::QueryFailed {
                    api: "QueryFullProcessImageNameW",
                    last_error,
                };
            }
            capacity = capacity.saturating_mul(2).min(32_768);
            continue;
        }
        return if last_error == ERROR_ACCESS_DENIED.0 {
            ProcessNameQuery::AccessDenied { last_error }
        } else {
            ProcessNameQuery::QueryFailed {
                api: "QueryFullProcessImageNameW",
                last_error,
            }
        };
    }
}
