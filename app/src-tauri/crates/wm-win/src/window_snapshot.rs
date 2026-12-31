//! 按指定 HWND 读取身份、屏幕边框及原始窗口位置。

mod native;
#[cfg(test)]
mod tests;

use native::Win32;
use windows::Win32::Foundation::{ERROR_INVALID_WINDOW_HANDLE, E_ACCESSDENIED, HWND};
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWNORMAL};
use wm_core::frame_geometry::{invisible_margins, FrameMargins, GeometryError, Rect};

/// 内存中的窗口身份令牌，不保留 Win32 资源。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WindowIdentity {
    hwnd: usize,
    owner: Owner,
    process_creation_time: u64,
}

impl std::fmt::Debug for WindowIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WindowIdentity")
            .finish_non_exhaustive()
    }
}

impl WindowIdentity {
    /// 所属进程 ID，仅供本 crate 内部做提权检测使用。
    ///
    /// 裸 PID 不对外公开：公开类型与日志都只用混淆标识，避免把进程标识
    /// 泄漏到上层或日志文件；提权检测要在已复核身份后按 PID 查令牌，
    /// 因此需要在 crate 内打开这条只读通道。
    pub(crate) fn pid(&self) -> u32 {
        self.owner.pid
    }

    /// 核对 WinEvent 所属线程，零值不能证明窗口身份。
    pub(crate) fn matches_thread(&self, thread: u32) -> bool {
        thread != 0 && self.owner.tid == thread
    }

    pub(crate) fn matches_owner(&self, pid: u32, thread: u32, birth: u64) -> bool {
        self.pid() == pid && self.matches_thread(thread) && self.process_creation_time == birth
    }

    /// 仅供本 crate 内部把已核实身份接回 Win32 调用；绝不对外公开裸 HWND，
    /// 上层（app/src-tauri）只见 `WindowSnapshot` 等安全类型。
    pub(crate) fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut std::ffi::c_void)
    }

    /// 供操作日志使用的匿名标识：同一会话内同一窗口稳定一致。
    ///
    /// 日志要能把同一窗口的多次操作对上，但不能写入原始 HWND/PID，
    /// 因此把身份四元组混进一个 u64；它只是混淆值，不回写真实句柄。
    pub fn anonymous_log_id(&self) -> u64 {
        // FNV-1a 逐项混入四元组，避免任一项不同就对不上同一窗口。
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for value in [
            self.hwnd as u64,
            u64::from(self.owner.pid),
            u64::from(self.owner.tid),
            self.process_creation_time,
        ] {
            for byte in value.to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        // splitmix64 收尾扩散，让相近句柄的混淆值不至于成串相近。
        hash ^= hash >> 30;
        hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        hash ^= hash >> 27;
        hash = hash.wrapping_mul(0x94d0_49bb_1331_11eb);
        hash ^ (hash >> 31)
    }

    #[cfg(test)]
    pub(crate) fn for_test(hwnd: usize, pid: u32, tid: u32, process_creation_time: u64) -> Self {
        Self {
            hwnd,
            owner: Owner { pid, tid },
            process_creation_time,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Normal,
    Minimized,
    Maximized,
}

/// 保留 WINDOWPLACEMENT 坐标语义。普通顶层窗口的位置为工作区坐标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPlacement {
    pub flags: u32,
    pub show_cmd: u32,
    pub min_pos: [i32; 2],
    pub max_pos: [i32; 2],
    /// 原始 `rcNormalPosition`，顺序为 left、top、right、bottom。
    pub normal_rect: [i32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSource {
    Dwm,
    OuterFallback { dwm_hresult: i32 },
}

/// 当前状态下的物理屏幕坐标。回退时 visible 等于 outer，边距为零。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameBounds {
    pub outer: Rect,
    pub visible: Rect,
    pub source: FrameSource,
    pub margins: FrameMargins,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowFrame {
    Current(FrameBounds),
    /// 最小化时的 GetWindowRect 原始端点，可能是占位坐标，只供观测。
    Minimized {
        raw_outer_edges: [i32; 4],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub identity: WindowIdentity,
    pub placement: WindowPlacement,
    pub state: WindowState,
    pub frame: WindowFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    WindowGone,
    AccessDenied { api: &'static str },
    ApiFailure { api: &'static str, hresult: i32 },
    IdentityMismatch,
    PlacementChanged,
    DpiContext,
    UnsupportedShowCommand(u32),
    Geometry(GeometryError),
}

/// 在 PMv2 调用线程按 HWND 只读采样，并在前后复核身份。
///
/// 这是多次系统调用组成的观测，无法识别同一线程中所有 HWND 复用。
pub fn read_window_snapshot(hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
    read_snapshot(&Win32, hwnd)
}

/// 仅将身份传给调用方。许可后仍绑定原身份，再开始读摆放与边框。
pub(crate) fn read_checked_snapshot(
    hwnd: HWND,
    allowed: impl FnOnce(&WindowIdentity) -> bool,
) -> Result<WindowSnapshot, SnapshotError> {
    checked_snapshot(&Win32, hwnd, allowed)
}

/// 复核已保存的身份。成功仅代表本次观测相符，调用方仍需处理竞态和写入错误。
pub fn verify_window_identity(hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
    verify_identity(&Win32, hwnd, identity)
}

type Edges = [i32; 4];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    pid: u32,
    tid: u32,
}

trait SnapshotApi {
    fn is_pm_v2(&self) -> bool;
    fn owner(&self, hwnd: HWND) -> Result<Owner, SnapshotError>;
    fn process_creation_time(&self, pid: u32) -> Result<u64, SnapshotError>;
    fn placement(&self, hwnd: HWND) -> Result<WindowPlacement, SnapshotError>;
    fn outer_frame(&self, hwnd: HWND) -> Result<Edges, SnapshotError>;
    fn dwm_frame(&self, hwnd: HWND) -> Result<Edges, i32>;
}

fn observe_identity(
    api: &impl SnapshotApi,
    hwnd: HWND,
    expected: Option<&WindowIdentity>,
) -> Result<WindowIdentity, SnapshotError> {
    let handle = hwnd.0 as usize;
    if expected.is_some_and(|identity| identity.hwnd != handle) {
        return Err(SnapshotError::IdentityMismatch);
    }
    let owner = api.owner(hwnd)?;
    if expected.is_some_and(|identity| identity.owner != owner) {
        return Err(SnapshotError::IdentityMismatch);
    }

    // PID 查询期间窗口可能被换掉。即使进程查询失败，也先检查 HWND 的归属。
    let process_creation_time = api.process_creation_time(owner.pid);
    if api.owner(hwnd)? != owner {
        return Err(SnapshotError::IdentityMismatch);
    }
    let identity = WindowIdentity {
        hwnd: handle,
        owner,
        process_creation_time: process_creation_time?,
    };
    if expected.is_some_and(|expected| *expected != identity) {
        return Err(SnapshotError::IdentityMismatch);
    }
    Ok(identity)
}

fn verify_identity(
    api: &impl SnapshotApi,
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<(), SnapshotError> {
    observe_identity(api, hwnd, Some(identity)).map(|_| ())
}

fn read_snapshot(api: &impl SnapshotApi, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
    if !api.is_pm_v2() {
        return Err(SnapshotError::DpiContext);
    }
    let identity = observe_identity(api, hwnd, None)?;
    sample_verified(api, hwnd, identity)
}

fn checked_snapshot(
    api: &impl SnapshotApi,
    hwnd: HWND,
    allowed: impl FnOnce(&WindowIdentity) -> bool,
) -> Result<WindowSnapshot, SnapshotError> {
    if !api.is_pm_v2() {
        return Err(SnapshotError::DpiContext);
    }
    let identity = observe_identity(api, hwnd, None)?;
    if !allowed(&identity) {
        return Err(SnapshotError::AccessDenied { api: "observation" });
    }
    verify_identity(api, hwnd, &identity)?;
    sample_verified(api, hwnd, identity)
}

fn sample_verified(
    api: &impl SnapshotApi,
    hwnd: HWND,
    identity: WindowIdentity,
) -> Result<WindowSnapshot, SnapshotError> {
    let sample = read_placement_and_frame(api, hwnd);
    // 窗口消失或换了身份时，单看几何错误可能会掩盖原因。
    verify_identity(api, hwnd, &identity)?;
    let (placement, state, frame) = sample?;
    Ok(WindowSnapshot {
        identity,
        placement,
        state,
        frame,
    })
}

fn read_placement_and_frame(
    api: &impl SnapshotApi,
    hwnd: HWND,
) -> Result<(WindowPlacement, WindowState, WindowFrame), SnapshotError> {
    let placement = api.placement(hwnd)?;
    let state = match placement.show_cmd as i32 {
        cmd if cmd == SW_SHOWNORMAL.0 => WindowState::Normal,
        cmd if cmd == SW_SHOWMINIMIZED.0 => WindowState::Minimized,
        cmd if cmd == SW_SHOWMAXIMIZED.0 => WindowState::Maximized,
        _ => return Err(SnapshotError::UnsupportedShowCommand(placement.show_cmd)),
    };
    let outer = api.outer_frame(hwnd)?;
    let frame = if state == WindowState::Minimized {
        WindowFrame::Minimized {
            raw_outer_edges: outer,
        }
    } else {
        WindowFrame::Current(read_bounds(api, hwnd, outer)?)
    };
    if api.placement(hwnd)? != placement {
        return Err(SnapshotError::PlacementChanged);
    }
    Ok((placement, state, frame))
}

fn read_bounds(
    api: &impl SnapshotApi,
    hwnd: HWND,
    raw_outer: Edges,
) -> Result<FrameBounds, SnapshotError> {
    let outer = rect_from_edges(raw_outer)?;
    let (visible, source) = match api.dwm_frame(hwnd) {
        Ok(raw_visible) => (Some(rect_from_edges(raw_visible)?), FrameSource::Dwm),
        Err(dwm_hresult) => match api_error("DwmGetWindowAttribute", dwm_hresult) {
            SnapshotError::ApiFailure { .. } => (None, FrameSource::OuterFallback { dwm_hresult }),
            error => return Err(error),
        },
    };
    let margins = invisible_margins(outer, visible).map_err(SnapshotError::Geometry)?;
    Ok(FrameBounds {
        outer,
        visible: visible.unwrap_or(outer),
        source,
        margins,
    })
}

fn rect_from_edges([left, top, right, bottom]: Edges) -> Result<Rect, SnapshotError> {
    if right <= left || bottom <= top {
        return Err(SnapshotError::Geometry(GeometryError::InvalidSize));
    }
    let overflow = SnapshotError::Geometry(GeometryError::Overflow);
    Ok(Rect {
        x: left,
        y: top,
        width: right.checked_sub(left).ok_or(overflow)?,
        height: bottom.checked_sub(top).ok_or(overflow)?,
    })
}

fn api_error(api: &'static str, hresult: i32) -> SnapshotError {
    if hresult == E_ACCESSDENIED.0 {
        SnapshotError::AccessDenied { api }
    } else if hresult == ERROR_INVALID_WINDOW_HANDLE.to_hresult().0 {
        SnapshotError::WindowGone
    } else {
        SnapshotError::ApiFailure { api, hresult }
    }
}
