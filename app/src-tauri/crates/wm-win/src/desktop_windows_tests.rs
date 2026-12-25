use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::DisplayState;
use wm_core::frame_geometry::{FrameMargins, Rect};

use super::{
    enumerate_desktop_windows_with, is_shell_desktop_class, snapshot_has_trusted_dwm_frame,
    DesktopWindowApi, DesktopWindowSnapshot,
};
use crate::monitor::{MonitorError, MonitorInfo};
use crate::window_snapshot::{
    FrameBounds, FrameSource, SnapshotError, WindowFrame, WindowIdentity, WindowPlacement,
    WindowSnapshot, WindowState,
};

struct FakeWindow {
    shell: bool,
    pid: Option<u32>,
    visible: bool,
    cloaked: Option<bool>,
    alive: bool,
    independent: Option<bool>,
    snapshot: Result<WindowSnapshot, SnapshotError>,
    monitor: Result<MonitorInfo, MonitorError>,
}

struct FakeApi {
    pm_v2: bool,
    enum_ok: bool,
    self_pid: u32,
    order: Vec<usize>,
    windows: HashMap<usize, FakeWindow>,
}

impl FakeApi {
    fn new() -> Self {
        Self {
            pm_v2: true,
            enum_ok: true,
            self_pid: 999,
            order: Vec::new(),
            windows: HashMap::new(),
        }
    }

    fn insert(&mut self, handle: usize, win: FakeWindow) {
        self.order.push(handle);
        self.windows.insert(handle, win);
    }
}

impl DesktopWindowApi for FakeApi {
    fn is_pm_v2(&self) -> bool {
        self.pm_v2
    }
    fn enum_top_level_windows(&self) -> Option<Vec<HWND>> {
        self.enum_ok
            .then(|| self.order.iter().map(|raw| HWND(*raw as *mut _)).collect())
    }
    fn self_pid(&self) -> u32 {
        self.self_pid
    }
    fn is_desktop_or_shell_window(&self, hwnd: HWND) -> bool {
        self.windows[&(hwnd.0 as usize)].shell
    }
    fn window_pid(&self, hwnd: HWND) -> Option<u32> {
        self.windows[&(hwnd.0 as usize)].pid
    }
    fn is_visible(&self, hwnd: HWND) -> bool {
        self.windows[&(hwnd.0 as usize)].visible
    }
    fn is_cloaked(&self, hwnd: HWND) -> Option<bool> {
        self.windows[&(hwnd.0 as usize)].cloaked
    }
    fn is_window(&self, hwnd: HWND) -> bool {
        self.windows[&(hwnd.0 as usize)].alive
    }
    fn is_independent_regular(&self, hwnd: HWND) -> Option<bool> {
        self.windows[&(hwnd.0 as usize)].independent
    }
    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        self.windows[&(hwnd.0 as usize)].snapshot
    }
    fn monitor_info(
        &self,
        hwnd: HWND,
        _identity: &WindowIdentity,
    ) -> Result<MonitorInfo, MonitorError> {
        self.windows[&(hwnd.0 as usize)].monitor.clone()
    }
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn make_snapshot(handle: usize, state: WindowState, frame: WindowFrame) -> WindowSnapshot {
    WindowSnapshot {
        identity: WindowIdentity::for_test(handle, 100 + handle as u32, 10, 42),
        placement: WindowPlacement {
            flags: 0,
            show_cmd: 1,
            min_pos: [0, 0],
            max_pos: [0, 0],
            normal_rect: [0, 0, 800, 600],
        },
        state,
        frame,
    }
}

fn make_current_frame(visible: Rect) -> WindowFrame {
    WindowFrame::Current(FrameBounds {
        outer: visible,
        visible,
        source: FrameSource::Dwm,
        margins: FrameMargins {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    })
}

fn base_window(handle: usize, state: WindowState) -> FakeWindow {
    FakeWindow {
        shell: false,
        pid: Some(100 + handle as u32),
        visible: true,
        cloaked: Some(false),
        alive: true,
        independent: Some(true),
        snapshot: Ok(make_snapshot(
            handle,
            state,
            make_current_frame(rect(10, 20, 800, 600)),
        )),
        monitor: Ok(MonitorInfo {
            monitor_key: "mon_0123456789abcdef".to_string(),
            work_area: rect(0, 0, 1920, 1040),
            dpi: Some(96),
        }),
    }
}

#[test]
fn non_pm_v2_and_enum_failure_return_none() {
    let mut api = FakeApi::new();
    api.pm_v2 = false;
    assert_eq!(enumerate_desktop_windows_with(&api), None);

    api.pm_v2 = true;
    api.enum_ok = false;
    assert_eq!(enumerate_desktop_windows_with(&api), None);
}

#[test]
fn excludes_non_qualifying_and_includes_normal_and_maximized() {
    let mut api = FakeApi::new();

    let mut shell = base_window(1, WindowState::Normal);
    shell.shell = true;
    api.insert(1, shell);

    let mut own = base_window(2, WindowState::Normal);
    own.pid = Some(999);
    api.insert(2, own);

    let mut hidden = base_window(3, WindowState::Normal);
    hidden.visible = false;
    api.insert(3, hidden);

    let mut cloaked = base_window(4, WindowState::Normal);
    cloaked.cloaked = Some(true);
    api.insert(4, cloaked);

    let mut non_ind = base_window(5, WindowState::Normal);
    non_ind.independent = Some(false);
    api.insert(5, non_ind);

    api.insert(6, base_window(6, WindowState::Minimized));
    api.insert(7, base_window(7, WindowState::Normal));
    api.insert(8, base_window(8, WindowState::Maximized));

    let got = enumerate_desktop_windows_with(&api).expect("should succeed");
    assert_eq!(
        got,
        vec![
            DesktopWindowSnapshot {
                identity: WindowIdentity::for_test(7, 107, 10, 42),
                monitor_key: "mon_0123456789abcdef".to_string(),
                work_area: rect(0, 0, 1920, 1040),
                visible_frame: rect(10, 20, 800, 600),
                display_state: DisplayState::Normal,
            },
            DesktopWindowSnapshot {
                identity: WindowIdentity::for_test(8, 108, 10, 42),
                monitor_key: "mon_0123456789abcdef".to_string(),
                work_area: rect(0, 0, 1920, 1040),
                visible_frame: rect(10, 20, 800, 600),
                display_state: DisplayState::Maximized,
            },
        ]
    );
}

#[test]
fn unreadable_alive_window_fails_closed() {
    for case in 0..5 {
        let mut api = FakeApi::new();
        let mut win = base_window(1, WindowState::Normal);
        match case {
            0 => win.pid = None,
            1 => win.cloaked = None,
            2 => win.independent = None,
            3 => {
                win.snapshot = Err(SnapshotError::AccessDenied {
                    api: "GetWindowPlacement",
                });
            }
            4 => win.monitor = Err(MonitorError::DpiContext),
            _ => unreachable!(),
        }
        api.insert(1, win);
        assert_eq!(enumerate_desktop_windows_with(&api), None, "case {case}");
    }
}

#[test]
fn inconsistent_minimized_frame_fails_closed() {
    let mut api = FakeApi::new();
    let mut win = base_window(1, WindowState::Normal);
    win.snapshot = Ok(make_snapshot(
        1,
        WindowState::Normal,
        WindowFrame::Minimized {
            raw_outer_edges: [-32000, -32000, -31840, -31972],
        },
    ));
    api.insert(1, win);
    assert_eq!(enumerate_desktop_windows_with(&api), None);
}

#[test]
fn window_gone_mid_enum_is_skipped() {
    let mut api = FakeApi::new();

    for (handle, kind) in [(1, 0), (2, 1), (3, 2), (4, 3), (5, 4)] {
        let mut win = base_window(handle, WindowState::Normal);
        match kind {
            0 => {
                win.pid = None;
                win.alive = false;
            }
            1 => {
                win.cloaked = None;
                win.alive = false;
            }
            2 => {
                win.independent = None;
                win.alive = false;
            }
            3 => win.snapshot = Err(SnapshotError::WindowGone),
            4 => win.monitor = Err(MonitorError::WindowGone),
            _ => unreachable!(),
        }
        api.insert(handle, win);
    }
    api.insert(6, base_window(6, WindowState::Normal));

    let got = enumerate_desktop_windows_with(&api).expect("gone windows should be skipped");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].identity, WindowIdentity::for_test(6, 106, 10, 42));
}

#[test]
fn shell_desktop_class_matches_expected_names() {
    assert!(is_shell_desktop_class("Progman"));
    assert!(is_shell_desktop_class("WorkerW"));
    assert!(is_shell_desktop_class("Shell_TrayWnd"));
    assert!(is_shell_desktop_class("Shell_SecondaryTrayWnd"));
    assert!(!is_shell_desktop_class("CabinetWClass"));
    assert!(!is_shell_desktop_class(""));
}

#[test]
fn snapshot_has_trusted_dwm_frame_accepts_only_non_negative_dwm_frame() {
    let valid = make_snapshot(
        1,
        WindowState::Normal,
        make_current_frame(rect(0, 0, 800, 600)),
    );
    assert!(snapshot_has_trusted_dwm_frame(&valid));

    let fallback = make_snapshot(
        1,
        WindowState::Normal,
        WindowFrame::Current(FrameBounds {
            outer: rect(0, 0, 800, 600),
            visible: rect(0, 0, 800, 600),
            source: FrameSource::OuterFallback {
                dwm_hresult: 0x8000_4005u32 as i32,
            },
            margins: FrameMargins {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        }),
    );
    assert!(!snapshot_has_trusted_dwm_frame(&fallback));

    for margins in [
        FrameMargins {
            left: -1,
            top: 0,
            right: 0,
            bottom: 0,
        },
        FrameMargins {
            left: 0,
            top: -1,
            right: 0,
            bottom: 0,
        },
        FrameMargins {
            left: 0,
            top: 0,
            right: -1,
            bottom: 0,
        },
        FrameMargins {
            left: 0,
            top: 0,
            right: 0,
            bottom: -1,
        },
    ] {
        let neg = make_snapshot(
            1,
            WindowState::Normal,
            WindowFrame::Current(FrameBounds {
                outer: rect(0, 0, 800, 600),
                visible: rect(0, 0, 800, 600),
                source: FrameSource::Dwm,
                margins,
            }),
        );
        assert!(!snapshot_has_trusted_dwm_frame(&neg));
    }

    let minimized = make_snapshot(
        1,
        WindowState::Minimized,
        WindowFrame::Minimized {
            raw_outer_edges: [-32000, -32000, -31840, -31972],
        },
    );
    assert!(!snapshot_has_trusted_dwm_frame(&minimized));
}

#[test]
fn outer_fallback_frame_fails_closed() {
    let mut api = FakeApi::new();
    let mut win = base_window(1, WindowState::Normal);
    win.snapshot = Ok(make_snapshot(
        1,
        WindowState::Normal,
        WindowFrame::Current(FrameBounds {
            outer: rect(10, 20, 816, 608),
            visible: rect(10, 20, 816, 608),
            source: FrameSource::OuterFallback {
                dwm_hresult: 0x8000_4005u32 as i32,
            },
            margins: FrameMargins {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        }),
    ));
    api.insert(1, win);
    assert_eq!(enumerate_desktop_windows_with(&api), None);
}

#[test]
fn negative_dwm_margin_fails_closed() {
    let mut api = FakeApi::new();
    let mut win = base_window(1, WindowState::Normal);
    win.snapshot = Ok(make_snapshot(
        1,
        WindowState::Normal,
        WindowFrame::Current(FrameBounds {
            outer: rect(10, 20, 800, 600),
            visible: rect(10, 20, 800, 600),
            source: FrameSource::Dwm,
            margins: FrameMargins {
                left: 8,
                top: 0,
                right: -1,
                bottom: 8,
            },
        }),
    ));
    api.insert(1, win);
    assert_eq!(enumerate_desktop_windows_with(&api), None);
}
