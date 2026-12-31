//! Win32 只读后端：复用既有快照/隐私/提权/工作区模块，补应用键、
//! 输入时间戳与 GUI 线程信号。完整路径与包应用身份只活在本文件局部变量内，
//! 转成不透明键后丢弃。
use std::cell::RefCell;

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    CloseHandle, SetLastError, BOOL, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, HWND, LPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowDisplayAffinity,
    GetWindowThreadProcessId, IsWindowVisible, GA_ROOT, GUITHREADINFO, GUI_INMOVESIZE, WNDENUMPROC,
};
use wm_core::frame_geometry::Rect;

use super::app_identity::{app_key_from_reading, ProcessAppReading};
use super::types::{GuiSignals, ObservationApi};
use super::AppKey;
use crate::elevation::{check_identity_elevation, ElevationCheck};
use crate::monitor::window_work_area;
use crate::process_privacy::{
    evaluate_privacy_check, query_window_process_name, PrivacyCheckVerdict,
};
use crate::window_snapshot::{
    read_checked_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowSnapshot,
};

// `GetTickCount64` 的 windows 绑定受未开启的 `Win32_System_SystemInfo` feature
// 门控；照 `hotkey/native.rs` 本地声明先例在此声明，不为单个调用改 Cargo。
#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
    // 同理只为这一个只读查询本地声明（Win8+ kernel32 导出），不为它新开
    // `Win32_Storage_Packaging_Appx` feature。返回 Win32 错误码。
    fn GetApplicationUserModelId(process: HANDLE, length: *mut u32, buffer: *mut u16) -> u32;
}

/// `APPMODEL_ERROR_NO_APPLICATION`：进程没有包应用身份（未打包或包内辅助进程）。
const APPMODEL_ERROR_NO_APPLICATION: u32 = 15703;

#[derive(Default)]
pub(super) struct NativeObservationApi {
    local_only_apps: Vec<String>,
}

impl NativeObservationApi {
    pub(super) fn for_config(config: &super::ObservationConfig) -> Self {
        Self {
            local_only_apps: config.local_only_apps.clone(),
        }
    }
}

/// 基线和后续事件经过同一入口。权限未知、共享宿主或显示保护不明时都不读外框。
pub(crate) fn observed_snapshot(
    hwnd: HWND,
    apps: &[String],
) -> Result<WindowSnapshot, SnapshotError> {
    read_checked_snapshot(hwnd, |id| {
        let process = query_window_process_name(hwnd, id);
        let mut affinity = 0;
        evaluate_privacy_check(&process, apps) == PrivacyCheckVerdict::Allowed
            && matches!(
                check_identity_elevation(hwnd, id),
                Ok(ElevationCheck::Writable)
            )
            && unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }.is_ok()
            && affinity == 0
    })
}

/// 进程句柄守卫：所有 `OpenProcess` 成功句柄都经它关闭，杜绝泄漏。
struct ProcessHandle(HANDLE);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl ObservationApi for NativeObservationApi {
    fn independent_top_level(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<bool> {
        let role = crate::auto_fit_target::query(hwnd)?;
        verify_window_identity(hwnd, identity).ok()?;
        Some(role)
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        observed_snapshot(hwnd, &self.local_only_apps)
    }

    fn owner_pid(&self, hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if tid != 0 {
            pid
        } else {
            0
        }
    }

    fn privacy_verdict(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        local_only_apps: &[String],
    ) -> PrivacyCheckVerdict {
        let query = query_window_process_name(hwnd, identity);
        evaluate_privacy_check(&query, local_only_apps)
    }

    fn app_key(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<AppKey> {
        // 与隐私查询同一防线：查路径前后各复核一次身份，防 PID 复用误绑。
        verify_window_identity(hwnd, identity).ok()?;
        // 路径与包身份在本调用内读取并转键，随局部变量离开作用域即丢弃。
        let key = read_process_app_key(identity.pid())?;
        verify_window_identity(hwnd, identity).ok()?;
        Some(key)
    }

    fn elevation(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<ElevationCheck, SnapshotError> {
        match check_identity_elevation(hwnd, identity) {
            Ok(check) => Ok(check),
            Err(SnapshotError::WindowGone) => Ok(ElevationCheck::ProcessGone),
            Err(error) => Err(error),
        }
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn is_cloaked(&self, hwnd: HWND) -> Option<bool> {
        let mut cloaked: u32 = 0;
        let result = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                std::ptr::from_mut(&mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        result.ok().map(|()| cloaked != 0)
    }

    fn work_area(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<Rect> {
        window_work_area(hwnd, identity).ok()
    }

    fn is_manual_drag_target(&self, hwnd: HWND) -> bool {
        gui_thread_info(hwnd)
            .is_some_and(|info| info.flags.0 & GUI_INMOVESIZE.0 != 0 && info.hwndMoveSize == hwnd)
    }

    fn manual_monitor(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Option<crate::monitor::MonitorInfo> {
        crate::monitor::window_monitor_info(hwnd, identity).ok()
    }

    fn last_input_tick(&self) -> Option<u32> {
        // 只读 dwTime 时间戳：绝不读任何按键/字符内容（模块硬约束）。
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let ok = unsafe { GetLastInputInfo(&mut info) }.as_bool();
        ok.then_some(info.dwTime)
    }

    fn tick_ms(&self) -> u64 {
        unsafe { GetTickCount64() }
    }

    fn gui_signals(&self, hwnd: HWND) -> Option<GuiSignals> {
        let info = gui_thread_info(hwnd)?;
        let in_move_size = info.flags.0 & GUI_INMOVESIZE.0 != 0 || info.hwndMoveSize == hwnd;
        let focus = info.hwndFocus;
        let focused = (!focus.0.is_null()
            && (focus == hwnd || unsafe { GetAncestor(focus, GA_ROOT) } == hwnd))
            || unsafe { GetForegroundWindow() } == hwnd;
        Some(GuiSignals {
            in_move_size,
            focused,
            caret_visible: !info.hwndCaret.0.is_null(),
        })
    }

    fn top_level_windows(&self) -> Vec<HWND> {
        thread_local! {
            static COLLECTED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        }
        unsafe extern "system" fn collect(hwnd: HWND, _lparam: LPARAM) -> BOOL {
            COLLECTED.with(|list| list.borrow_mut().push(hwnd.0 as usize));
            BOOL(1)
        }
        let callback: WNDENUMPROC = Some(collect);
        COLLECTED.with(|list| list.borrow_mut().clear());
        let _ = unsafe { EnumWindows(callback, LPARAM(0)) };
        COLLECTED.with(|list| {
            list.borrow_mut()
                .drain(..)
                .map(|raw| HWND(raw as *mut std::ffi::c_void))
                .collect()
        })
    }
}

fn gui_thread_info(hwnd: HWND) -> Option<GUITHREADINFO> {
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if tid == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(tid, &mut info) }.ok()?;
    Some(info)
}

/// 同一进程句柄上读完整路径与包应用身份并当场转键（仅 `app_key` 内部使用）。
/// 包身份查询失败（除「无应用身份」外）一律失败关闭，绝不退回路径猜测。
fn read_process_app_key(pid: u32) -> Option<AppKey> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe {
        SetLastError(ERROR_SUCCESS);
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
    }
    .ok()?;
    let _guard = ProcessHandle(handle);
    let image_path = query_full_image_name(handle)?;
    let aumid = query_app_user_model_id(handle)?;
    let reading = match &aumid {
        Some(aumid) => ProcessAppReading::Packaged {
            aumid,
            image_path: &image_path,
        },
        None => ProcessAppReading::Unpackaged {
            image_path: &image_path,
        },
    };
    app_key_from_reading(reading)
}

/// 包应用身份：`Some(Some)` 有身份，`Some(None)` 确认没有，`None` 查询失败。
/// 上限取系统规定的 130 字符，超出即视为异常读数。
fn query_app_user_model_id(process: HANDLE) -> Option<Option<String>> {
    let mut buffer = vec![0u16; 130];
    let mut length = buffer.len() as u32;
    let code = unsafe { GetApplicationUserModelId(process, &mut length, buffer.as_mut_ptr()) };
    match code {
        0 => {
            let used = (length as usize).min(buffer.len());
            let text = &buffer[..used];
            let end = text
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(text.len());
            String::from_utf16(&text[..end]).ok().map(Some)
        }
        APPMODEL_ERROR_NO_APPLICATION => Some(None),
        _ => None,
    }
}

fn query_full_image_name(process: HANDLE) -> Option<String> {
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
            return Some(String::from_utf16_lossy(&buffer[..size as usize]));
        };
        if crate::win32_error_code(error) != ERROR_INSUFFICIENT_BUFFER.0 || capacity >= 32_768 {
            return None;
        }
        capacity = capacity.saturating_mul(2).min(32_768);
    }
}
