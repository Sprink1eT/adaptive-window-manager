//! 内部共享的 Win32 基础设施：进程路径查询、消息窗注册与消息泵。
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, HINSTANCE, HWND,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, RegisterClassW,
    TranslateMessage, UnregisterClassW, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE,
    WNDCLASSW, WNDPROC,
};

/// 读取进程完整可执行路径，失败时返回紧邻的 Win32 错误码。
/// 完整路径仅用于当前调用内转键或剥离 basename，严禁外传或写日志。
pub(crate) fn query_process_image_name(process: HANDLE) -> Result<String, u32> {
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
        let Err(error) = result else {
            return Ok(String::from_utf16_lossy(&buffer[..size as usize]));
        };
        let code = crate::win32_error_code(error);
        if code != ERROR_INSUFFICIENT_BUFFER.0 || capacity >= 32_768 {
            return Err(code);
        }
        capacity = capacity.saturating_mul(2).min(32_768);
    }
}

/// 生成进程内唯一的窗口类名，防止同进程多个运行时相互覆盖窗口类。
pub(crate) fn unique_class_name(prefix: &str) -> Vec<u16> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("{prefix}_{}_{}", std::process::id(), serial);
    name.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 注册唯一窗口类并创建仅收消息的隐藏窗口；失败时自动注销类名，零残留。
pub(crate) fn create_message_window(
    prefix: &str,
    wndproc: WNDPROC,
) -> Result<(HWND, Vec<u16>, HINSTANCE), u32> {
    let class_name = unique_class_name(prefix);
    let class_ptr = PCWSTR(class_name.as_ptr());
    let instance = HINSTANCE(
        unsafe { GetModuleHandleW(None) }
            .map_err(crate::win32_error_code)?
            .0,
    );
    let class = WNDCLASSW {
        lpfnWndProc: wndproc,
        hInstance: instance,
        lpszClassName: class_ptr,
        ..Default::default()
    };
    let atom = unsafe {
        SetLastError(ERROR_SUCCESS);
        RegisterClassW(&class)
    };
    if atom == 0 {
        return Err(unsafe { GetLastError() }.0);
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_ptr,
            class_ptr,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            instance,
            None,
        )
    };
    match hwnd {
        Ok(hwnd) => Ok((hwnd, class_name, instance)),
        Err(error) => {
            let code = crate::win32_error_code(error);
            let _ = unsafe { UnregisterClassW(class_ptr, instance) };
            Err(code)
        }
    }
}

/// 销毁消息窗口并注销其独占窗口类。
pub(crate) fn destroy_message_window(hwnd: HWND, class_name: &[u16], instance: HINSTANCE) {
    let _ = unsafe { DestroyWindow(hwnd) };
    let _ = unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), instance) };
}

/// 运行当前线程的消息泵，直至收到 `WM_QUIT` 或 `GetMessageW` 报错。
pub(crate) fn message_loop() {
    let mut message = MSG::default();
    loop {
        let fetched = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if fetched.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
