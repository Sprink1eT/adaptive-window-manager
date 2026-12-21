use super::super::native::NativeObservationApi;
use super::super::ObservationApi;
use super::{Reader, SelectionPolicy};
use crate::elevation::selection_blocked;
use crate::process_privacy::{
    evaluate_privacy_check, query_window_process_name, PrivacyCheckVerdict, ProcessNameQuery,
};
use crate::window_snapshot::{
    read_window_snapshot, FrameSource, SnapshotError, WindowFrame, WindowSnapshot, WindowState,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
};
use wm_core::selection::Target;

pub(super) struct Windows;

impl Reader for Windows {
    fn foreground(&self) -> HWND {
        unsafe { GetForegroundWindow() }
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
    }

    fn inspect(
        &self,
        snapshot: &WindowSnapshot,
        policy: SelectionPolicy<'_>,
    ) -> Result<bool, Target> {
        let id = &snapshot.identity;
        let hwnd = id.hwnd();
        if unsafe { hwnd == GetDesktopWindow() || hwnd == GetShellWindow() } {
            return Err(Target::Desktop);
        }
        let class = class_name(hwnd).ok_or(Target::Unknown)?;
        let process = query_window_process_name(hwnd, id);
        let api = NativeObservationApi;
        let protected = candidate(
            classify(id.pid(), &class, &process, policy.local_only_apps),
            || {
                permission(
                    api.independent_top_level(hwnd, id),
                    api.is_visible(hwnd),
                    api.is_cloaked(hwnd),
                    snapshot.state,
                )
            },
            || {
                check_screen(snapshot, policy.fullscreen_hint_guaranteed, || {
                    screen_rect(hwnd)
                })
            },
        )?;
        match selection_blocked(id) {
            Some(false) => Ok(protected),
            Some(true) => Err(Target::Elevated),
            None => Err(Target::Unknown),
        }
    }
}

pub(super) fn candidate(
    classification: Result<bool, Target>,
    permitted: impl FnOnce() -> Result<(), Target>,
    screen: impl FnOnce() -> Result<(), Target>,
) -> Result<bool, Target> {
    // 桌面、系统界面与适窗自身始终跳过。其余前台即使无法入组，
    // 也必须先处理无法继续显示提示的真全屏，避免静默收集。
    if matches!(classification, Err(Target::Desktop | Target::Excluded)) {
        return classification;
    }
    screen()?;
    let protected = classification?;
    permitted()?;
    Ok(protected)
}

fn class_name(hwnd: HWND) -> Option<String> {
    let mut buffer = [0u16; 257];
    let n = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if n <= 0 || n as usize >= buffer.len() - 1 {
        return None;
    }
    String::from_utf16(&buffer[..n as usize]).ok()
}

// 只使用系统类名与已核实的进程 basename，绝不读标题、内容、图标或输入信号。
pub(super) fn classify(
    pid: u32,
    class: &str,
    process: &ProcessNameQuery,
    apps: &[String],
) -> Result<bool, Target> {
    if pid == 0 || class.is_empty() {
        return Err(Target::Unknown);
    }
    if pid == std::process::id() {
        return Err(Target::Excluded);
    }
    let class = class.to_ascii_lowercase();
    match class.as_str() {
        "progman" | "workerw" => return Err(Target::Desktop),
        "shell_traywnd"
        | "shell_secondarytraywnd"
        | "notifyiconoverflowwindow"
        | "toplevelwindowforoverflowxamlisland"
        | "shell_inputswitchtoplevelwindow"
        | "tasklistthumbnailwnd"
        | "shell_dim"
        | "taskswitcherwnd"
        | "multitaskingviewframe"
        | "xamlexplorerhostislandwindow"
        | "windows.ui.core.corewindow"
        | "alttabwnd"
        | "alttab_view"
        | "notificationcenter"
        | "startmenu" => return Err(Target::Excluded),
        _ => {}
    }
    let ProcessNameQuery::Resolved { executable_name } = process else {
        return Err(Target::Unknown);
    };
    match executable_name.as_str() {
        "startmenuexperiencehost.exe"
        | "shellexperiencehost.exe"
        | "shellhost.exe"
        | "searchhost.exe"
        | "searchapp.exe"
        | "textinputhost.exe"
        | "lockapp.exe" => return Err(Target::Excluded),
        // Explorer 既托管系统界面又托管文件夹，只放行可辨认的文件夹窗口。
        "explorer.exe" if !matches!(class.as_str(), "cabinetwclass" | "explorewclass") => {
            return Err(Target::Excluded)
        }
        // 共享宿主的名字不能证明实际应用的隐私状态。
        "applicationframehost.exe" => return Err(Target::Unknown),
        _ => {}
    }
    match evaluate_privacy_check(process, apps) {
        PrivacyCheckVerdict::Allowed => Ok(false),
        PrivacyCheckVerdict::SkippedPrivacyApp => Ok(true),
        PrivacyCheckVerdict::RefusedUnverifiable { .. } => Err(Target::Unknown),
    }
}

pub(super) fn permission(
    independent: Option<bool>,
    visible: bool,
    cloaked: Option<bool>,
    state: WindowState,
) -> Result<(), Target> {
    if !independent.ok_or(Target::Unknown)?
        || !visible
        || cloaked.ok_or(Target::Unknown)?
        || state == WindowState::Minimized
    {
        return Err(Target::Excluded);
    }
    Ok(())
}

fn screen_rect(hwnd: HWND) -> Option<RECT> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.0.is_null() || !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    Some(info.rcMonitor)
}

// PMv2 下比较整屏四边。不能拿工作区、回退外框或仅尺寸相等证明真全屏。
pub(super) fn check_screen(
    snapshot: &WindowSnapshot,
    guaranteed: bool,
    screen: impl FnOnce() -> Option<RECT>,
) -> Result<(), Target> {
    if guaranteed || snapshot.state == WindowState::Maximized {
        return Ok(());
    }
    let WindowFrame::Current(frame) = snapshot.frame else {
        return Err(Target::Unknown);
    };
    let screen = screen().ok_or(Target::Unknown)?;
    if frame.source != FrameSource::Dwm
        || screen.left >= screen.right
        || screen.top >= screen.bottom
    {
        return Err(Target::Unknown);
    }
    let r = frame.visible;
    if r.x <= screen.left
        && r.y <= screen.top
        && i64::from(r.x) + i64::from(r.width) >= i64::from(screen.right)
        && i64::from(r.y) + i64::from(r.height) >= i64::from(screen.bottom)
    {
        return Err(Target::FullscreenBlocked);
    }
    Ok(())
}
