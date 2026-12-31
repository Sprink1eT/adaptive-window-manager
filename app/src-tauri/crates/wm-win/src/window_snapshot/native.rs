use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use super::{api_error, Edges, Owner, SnapshotApi, SnapshotError, WindowPlacement};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_SUCCESS, FILETIME, HANDLE, HWND, RECT,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsWindow, WINDOWPLACEMENT,
};

pub(super) struct Win32;

fn edges(rect: RECT) -> Edges {
    [rect.left, rect.top, rect.right, rect.bottom]
}

impl SnapshotApi for Win32 {
    fn is_pm_v2(&self) -> bool {
        unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        }
    }

    fn owner(&self, hwnd: HWND) -> Result<Owner, SnapshotError> {
        if hwnd.0.is_null() {
            return Err(SnapshotError::WindowGone);
        }
        let mut pid = 0;
        // 零返回时先读取该调用的错误，再用 IsWindow 补充没有明确错误码的情形。
        let tid = unsafe {
            SetLastError(ERROR_SUCCESS);
            GetWindowThreadProcessId(hwnd, Some(&mut pid))
        };
        if tid != 0 && pid != 0 {
            return Ok(Owner { pid, tid });
        }
        let error = api_error(
            "GetWindowThreadProcessId",
            unsafe { GetLastError() }.to_hresult().0,
        );
        match error {
            SnapshotError::ApiFailure { .. } if !unsafe { IsWindow(hwnd) }.as_bool() => {
                Err(SnapshotError::WindowGone)
            }
            _ => Err(error),
        }
    }

    fn process_creation_time(&self, pid: u32) -> Result<u64, SnapshotError> {
        let process = unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                .map_err(|error| api_error("OpenProcess", error.code().0))?;
            // 仅管理 OpenProcess 返回的自有句柄，窗口句柄由系统及其创建线程管理。
            OwnedHandle::from_raw_handle(handle.0)
        };
        let (mut creation, mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        unsafe {
            GetProcessTimes(
                HANDLE(process.as_raw_handle()),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        }
        .map_err(|error| api_error("GetProcessTimes", error.code().0))?;
        Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
    }

    fn placement(&self, hwnd: HWND) -> Result<WindowPlacement, SnapshotError> {
        let mut native = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe {
            SetLastError(ERROR_SUCCESS);
            GetWindowPlacement(hwnd, &mut native)
        }
        .map_err(|error| api_error("GetWindowPlacement", error.code().0))?;
        Ok(WindowPlacement {
            flags: native.flags.0,
            show_cmd: native.showCmd,
            min_pos: [native.ptMinPosition.x, native.ptMinPosition.y],
            max_pos: [native.ptMaxPosition.x, native.ptMaxPosition.y],
            normal_rect: edges(native.rcNormalPosition),
        })
    }

    fn outer_frame(&self, hwnd: HWND) -> Result<Edges, SnapshotError> {
        let mut rect = RECT::default();
        unsafe {
            SetLastError(ERROR_SUCCESS);
            GetWindowRect(hwnd, &mut rect)
        }
        .map_err(|error| api_error("GetWindowRect", error.code().0))?;
        Ok(edges(rect))
    }

    fn dwm_frame(&self, hwnd: HWND) -> Result<Edges, i32> {
        let mut rect = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                std::ptr::from_mut(&mut rect).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .map_err(|error| error.code().0)?;
        Ok(edges(rect))
    }
}
