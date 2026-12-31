//! Win32 只读后端：复用既有快照/隐私/提权/工作区模块，补应用键、
//! 输入时间戳与 GUI 线程信号。完整路径与包应用身份只活在本文件局部变量内，
//! 转成不透明键后丢弃。
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::{SetLastError, BOOL, ERROR_SUCCESS, HANDLE, HWND, LPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    IsWindowVisible, GA_ROOT, GUITHREADINFO, GUI_INMOVESIZE, WNDENUMPROC,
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
    read_window_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowSnapshot,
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

pub(super) struct NativeObservationApi;

impl ObservationApi for NativeObservationApi {
    fn independent_top_level(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<bool> {
        let role = crate::auto_fit_target::query(hwnd)?;
        verify_window_identity(hwnd, identity).ok()?;
        Some(role)
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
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
        crate::window_cloaked(hwnd)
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
        unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let list = unsafe { &mut *(lparam.0 as *mut Vec<usize>) };
            list.push(hwnd.0 as usize);
            BOOL(1)
        }
        let mut raw_handles: Vec<usize> = Vec::new();
        let callback: WNDENUMPROC = Some(collect);
        let _ = unsafe {
            EnumWindows(
                callback,
                LPARAM(std::ptr::from_mut(&mut raw_handles) as isize),
            )
        };
        raw_handles
            .into_iter()
            .map(|raw| HWND(raw as *mut std::ffi::c_void))
            .collect()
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

/// 在同一次 `OpenProcess` 调用内同时得出不透明应用键与小写程序名，前后各复核身份。
pub(super) fn read_window_app_key_and_name(
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Option<(AppKey, String)> {
    verify_window_identity(hwnd, identity).ok()?;
    let pair = read_process_app_identity(identity.pid())?;
    verify_window_identity(hwnd, identity).ok()?;
    Some(pair)
}

/// 同一进程句柄上读完整路径与包应用身份并当场转键（仅本模块内部使用）。
/// 包身份查询失败（除「无应用身份」外）一律失败关闭，绝不退回路径猜测。
fn read_process_app_key(pid: u32) -> Option<AppKey> {
    read_process_app_identity(pid).map(|(key, _)| key)
}

fn read_process_app_identity(pid: u32) -> Option<(AppKey, String)> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe {
        SetLastError(ERROR_SUCCESS);
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
    }
    .ok()?;
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let handle = HANDLE(_guard.as_raw_handle());
    let image_path = crate::win32_common::query_process_image_name(handle).ok()?;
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
    let key = app_key_from_reading(reading)?;
    let name = crate::process_privacy::extract_lowercase_basename(&image_path)?;
    Some((key, name))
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
