use super::{ElevationApi, ElevationQueryError, OpenedProcess};
use windows::core::Error;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, HWND,
};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TokenUIAccess, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use wm_core::elevation::{IntegrityLevel, ProcessPrivilege};

pub(super) struct Win32Elevation;

/// 令牌句柄守卫：所有打开的令牌都经它关闭，杜绝句柄泄漏。
struct TokenHandle(HANDLE);

impl Drop for TokenHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl ElevationApi for Win32Elevation {
    fn self_privilege_raw(&self) -> Result<ProcessPrivilege, ElevationQueryError> {
        // GetCurrentProcess 返回伪句柄，不归我们关闭，只借它打开本进程令牌。
        let process = unsafe { GetCurrentProcess() };
        privilege_of_process(process)
    }

    fn open_process(&self, pid: u32) -> Result<OpenedProcess, ElevationQueryError> {
        // 只申请查询受限信息：PROCESS_QUERY_INFORMATION 对受保护进程更容易被拒，
        // 且超出了读令牌所需的最小权限。
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        };
        match result {
            Ok(handle) => Ok(OpenedProcess(handle.0 as usize as u64)),
            Err(error) => Err(query_error("OpenProcess", &error)),
        }
    }

    fn privilege_of_opened(
        &self,
        opened: &OpenedProcess,
    ) -> Result<ProcessPrivilege, ElevationQueryError> {
        let handle = HANDLE(opened.0 as usize as *mut core::ffi::c_void);
        privilege_of_process(handle)
    }

    fn close_process(&self, opened: &OpenedProcess) {
        if opened.0 != 0 {
            let handle = HANDLE(opened.0 as usize as *mut core::ffi::c_void);
            let _ = unsafe { CloseHandle(handle) };
        }
    }

    fn window_pid(&self, hwnd: HWND) -> u32 {
        if hwnd.0.is_null() {
            return 0;
        }
        let mut pid = 0u32;
        let tid = unsafe {
            SetLastError(ERROR_SUCCESS);
            GetWindowThreadProcessId(hwnd, Some(&mut pid))
        };
        if tid != 0 {
            pid
        } else {
            0
        }
    }
}

fn privilege_of_process(process: HANDLE) -> Result<ProcessPrivilege, ElevationQueryError> {
    let mut token = HANDLE(std::ptr::null_mut());
    unsafe {
        SetLastError(ERROR_SUCCESS);
        OpenProcessToken(process, TOKEN_QUERY, &mut token)
    }
    .map_err(|error| query_error("OpenProcessToken", &error))?;
    // 令牌句柄由守卫持有到读完两项信息，函数返回时自动关闭。
    let _guard = TokenHandle(token);
    Ok(ProcessPrivilege {
        integrity: integrity_level(token)?,
        ui_access: ui_access(token)?,
    })
}

/// 两段式读取完整性级别 SID 的末位 RID。
///
/// SID 长度可变：先以空缓冲查到所需字节数（预期 `ERROR_INSUFFICIENT_BUFFER`），
/// 再按精确字节数分配对齐缓冲读 `TOKEN_MANDATORY_LABEL`，最后取末位子权威。
/// 硬编码小缓冲在长 SID 场景可能越界或失败，故不用固定大小。
fn integrity_level(token: HANDLE) -> Result<IntegrityLevel, ElevationQueryError> {
    let mut needed: u32 = 0;
    let first = unsafe {
        SetLastError(ERROR_SUCCESS);
        GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed)
    };
    if let Ok(()) = first {
        // 空缓冲居然成功说明没有拿到长度信息，按查询失败上带而不猜测。
        return Err(ElevationQueryError {
            api: "GetTokenInformation",
            last_error: 0,
        });
    }
    let error = first.unwrap_err();
    let code = last_error_of(&error);
    if code != ERROR_INSUFFICIENT_BUFFER.0 {
        return Err(ElevationQueryError {
            api: "GetTokenInformation",
            last_error: code,
        });
    }
    if needed == 0 {
        return Err(ElevationQueryError {
            api: "GetTokenInformation",
            last_error: code,
        });
    }
    // 按 u64 字分配以保证 SID_AND_ATTRIBUTES 里的指针对齐，长度仍是精确字节数。
    let words = (needed as usize).div_ceil(8);
    let mut buffer = vec![0u64; words];
    let pointer = buffer.as_mut_ptr().cast::<core::ffi::c_void>();
    let mut returned: u32 = 0;
    unsafe {
        SetLastError(ERROR_SUCCESS);
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(pointer),
            needed,
            &mut returned,
        )
    }
    .map_err(|error| query_error("GetTokenInformation", &error))?;
    last_rid(pointer, returned)
}

/// 从已填好的 `TOKEN_MANDATORY_LABEL` 缓冲里取 SID 末位子权威 RID。
fn last_rid(
    pointer: *mut core::ffi::c_void,
    returned: u32,
) -> Result<IntegrityLevel, ElevationQueryError> {
    if (returned as usize) < std::mem::size_of::<TOKEN_MANDATORY_LABEL>() {
        return Err(ElevationQueryError {
            api: "GetTokenInformation",
            last_error: 0,
        });
    }
    // 缓冲由调用方持有且刚填满，SID 指针在其存活期内有效；只在此取末位 RID。
    let sid = unsafe { (*(pointer.cast::<TOKEN_MANDATORY_LABEL>())).Label.Sid };
    if sid.0.is_null() {
        return Err(ElevationQueryError {
            api: "GetSidSubAuthorityCount",
            last_error: 0,
        });
    }
    let count_pointer = unsafe { GetSidSubAuthorityCount(sid) };
    if count_pointer.is_null() {
        return Err(ElevationQueryError {
            api: "GetSidSubAuthorityCount",
            last_error: 0,
        });
    }
    let count = unsafe { *count_pointer };
    if count == 0 {
        // 没有子权威就没有 RID 可比，宁可查询失败也不编一个级别出来。
        return Err(ElevationQueryError {
            api: "GetSidSubAuthorityCount",
            last_error: 0,
        });
    }
    let rid_pointer = unsafe { GetSidSubAuthority(sid, u32::from(count - 1)) };
    if rid_pointer.is_null() {
        return Err(ElevationQueryError {
            api: "GetSidSubAuthority",
            last_error: 0,
        });
    }
    Ok(IntegrityLevel::from_rid(unsafe { *rid_pointer }))
}

/// 读取 `TokenUIAccess`：固定 DWORD，非零即代表该令牌带 UIAccess。
fn ui_access(token: HANDLE) -> Result<bool, ElevationQueryError> {
    let mut value: u32 = 0;
    let mut returned: u32 = 0;
    unsafe {
        SetLastError(ERROR_SUCCESS);
        GetTokenInformation(
            token,
            TokenUIAccess,
            Some(std::ptr::from_mut(&mut value).cast::<core::ffi::c_void>()),
            std::mem::size_of::<u32>() as u32,
            &mut returned,
        )
    }
    .map_err(|error| query_error("GetTokenInformation", &error))?;
    Ok(value != 0)
}

fn query_error(api: &'static str, error: &Error) -> ElevationQueryError {
    ElevationQueryError {
        api,
        last_error: last_error_of(error),
    }
}

/// 取该次调用紧后的 Win32 错误码；清零在调用前已做，残留非零码不会误判到这次失败。
fn last_error_of(error: &Error) -> u32 {
    let raw = unsafe { GetLastError() }.0;
    if raw != 0 {
        return raw;
    }
    // 兜底：从 HRESULT 低 16 位取 Win32 码（如 0x80070005 → 5）。
    let hresult_code = error.code().0 as u32 & 0xffff;
    if hresult_code != 0 {
        hresult_code
    } else {
        error.code().0 as u32
    }
}
