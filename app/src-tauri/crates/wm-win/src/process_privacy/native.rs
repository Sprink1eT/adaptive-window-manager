use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use super::{extract_lowercase_basename, PrivacyApi, ProcessNameQuery};
use crate::window_snapshot::{verify_window_identity, SnapshotError, WindowIdentity};
use windows::Win32::Foundation::{
    SetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_SUCCESS, HANDLE, HWND,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

pub(super) struct Win32Privacy;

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
        Err(error) => return map_open_error(crate::win32_error_code(error)),
    };
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    query_full_image_name(HANDLE(_guard.as_raw_handle()))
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
fn query_full_image_name(process: HANDLE) -> ProcessNameQuery {
    match crate::win32_common::query_process_image_name(process) {
        Ok(full_path) => match extract_lowercase_basename(&full_path) {
            Some(executable_name) => ProcessNameQuery::Resolved { executable_name },
            None => ProcessNameQuery::QueryFailed {
                api: "QueryFullProcessImageNameW",
                last_error: 0,
            },
        },
        Err(last_error) if last_error == ERROR_ACCESS_DENIED.0 => {
            ProcessNameQuery::AccessDenied { last_error }
        }
        Err(last_error) => ProcessNameQuery::QueryFailed {
            api: "QueryFullProcessImageNameW",
            last_error,
        },
    }
}
