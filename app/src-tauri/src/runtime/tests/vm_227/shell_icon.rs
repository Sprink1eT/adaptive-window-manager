//! 只查询本夹具图标。基线无结果或期间 Shell 重启时，独立 Shell 检查记未验。
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};

#[repr(C)]
struct NotifyIconIdentifier {
    size: u32,
    window: HWND,
    id: u32,
    guid: GUID,
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconGetRect(identifier: *const NotifyIconIdentifier, location: *mut RECT)
        -> i32;
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct WindowOwner {
    window: usize,
    process: u32,
    thread: u32,
}

impl WindowOwner {
    fn capture(window: HWND) -> Option<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        (thread != 0 && process != 0).then_some(Self {
            window: window.0 as usize,
            process,
            thread,
        })
    }

    fn hwnd(self) -> HWND {
        HWND(self.window as *mut std::ffi::c_void)
    }
}

pub(super) struct ShellIcon {
    owner: WindowOwner,
    shell: WindowOwner,
    id: u32,
}

impl ShellIcon {
    pub(super) fn capture() -> Option<Self> {
        let shell = shell_owner()?;
        let owner = own_tray_host()?;
        // 锁定的 tray-icon 0.27 在创建本轮首个图标时只用前两个计数值。
        // 正向 Shell 查询成功且唯一后才保存身份，依赖变化时按未验处理。
        let mut ids = (1..=2).filter(|id| shell_has_icon(owner, *id));
        let id = ids.next()?;
        if ids.next().is_some() || shell_owner() != Some(shell) {
            return None;
        }
        Some(Self { owner, shell, id })
    }

    pub(super) fn after_exit(&self) -> &'static str {
        if shell_owner() != Some(self.shell) {
            return "unverified";
        }
        let icon_present = shell_has_icon(self.owner, self.id);
        let host = WindowOwner::capture(self.owner.hwnd());
        // 出现查询失败时，复核仍是正向基线对应的 Shell 窗口和线程。
        if shell_owner() != Some(self.shell) {
            return "unverified";
        }
        match (icon_present, host) {
            (true, _) => "retained",
            (false, None) => "verified",
            (false, Some(current)) if current == self.owner => "retained",
            (false, Some(_)) => "unverified",
        }
    }
}

fn shell_has_icon(owner: WindowOwner, id: u32) -> bool {
    let identifier = NotifyIconIdentifier {
        size: std::mem::size_of::<NotifyIconIdentifier>() as u32,
        window: owner.hwnd(),
        id,
        guid: GUID::from_u128(0),
    };
    (unsafe { Shell_NotifyIconGetRect(&identifier, &mut RECT::default()) }) == 0
}

fn shell_owner() -> Option<WindowOwner> {
    find_top_level("Shell_TrayWnd", None).and_then(WindowOwner::capture)
}

fn own_tray_host() -> Option<WindowOwner> {
    let mut previous = None;
    let mut result = None;
    for _ in 0..64 {
        let Some(window) = find_top_level("tray_icon_app", previous) else {
            return result;
        };
        previous = Some(window);
        let Some(owner) = WindowOwner::capture(window) else {
            continue;
        };
        if owner.process == std::process::id() && result.replace(owner).is_some() {
            return None;
        }
    }
    None
}

fn find_top_level(class: &str, previous: Option<HWND>) -> Option<HWND> {
    let encoded: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
    unsafe {
        FindWindowExW(
            None,
            previous.unwrap_or_default(),
            PCWSTR(encoded.as_ptr()),
            PCWSTR::null(),
        )
    }
    .ok()
}

// 真实菜单、ExitGate 和 AppHandle 走生产入口，RunEvent 循环在本夹具中装配。
pub(super) struct Shell {
    app: tauri::AppHandle,
    pub(super) runtime: crate::runtime::ProductionRuntime,
    exit_gate: std::sync::Arc<crate::tray::ExitGate>,
}

impl Shell {
    pub(super) fn dispatch(&self, action: &'static str) -> std::time::Instant {
        self.dispatch_signaled(action, None)
    }

    pub(super) fn dispatch_signaled(
        &self,
        action: &'static str,
        signal: Option<std::sync::mpsc::Sender<std::time::Instant>>,
    ) -> std::time::Instant {
        let (send, receipt) = std::sync::mpsc::channel();
        let runtime = self.runtime.clone();
        let gate = self.exit_gate.clone();
        self.app
            .run_on_main_thread(move || {
                let started = std::time::Instant::now();
                if let Some(signal) = signal {
                    let _ = signal.send(started);
                }
                crate::tray::dispatch_tray_menu_event(&runtime, &gate, action);
                let _ = send.send(started);
            })
            .unwrap();
        receipt.recv_timeout(super::WAIT).expect("menu dispatch")
    }

    fn tray_baseline(&self) -> Option<ShellIcon> {
        let (send, reply) = std::sync::mpsc::channel();
        let app = self.app.clone();
        self.app
            .run_on_main_thread(move || {
                let _ = send.send(app.tray_by_id(crate::tray::TRAY_ID).is_some());
            })
            .unwrap();
        assert_eq!(reply.recv_timeout(super::WAIT), Ok(true));
        optional_shell_query(|| {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(800);
            loop {
                if let Some(icon) = ShellIcon::capture() {
                    return Some(icon);
                }
                if std::time::Instant::now() >= until {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        })
        .flatten()
    }
}

fn optional_shell_query<T: Send + 'static>(
    query: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (send, receipt) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("fixture-shell-readback".into())
        .spawn(move || {
            let _ = send.send(query());
        })
        .ok()?;
    receipt.recv_timeout(std::time::Duration::from_secs(1)).ok()
}

type ShellResult<T> = std::thread::Result<(T, Option<ShellIcon>)>;

fn build_shell<T: Send + 'static>(
    runtime: crate::runtime::ProductionRuntime,
    work: impl FnOnce(&Shell) -> T + Send + 'static,
    result: std::sync::mpsc::Sender<ShellResult<T>>,
) -> tauri::App {
    use std::sync::Arc;

    use crate::tray;
    tauri::Builder::default()
        .any_thread()
        .manage(runtime.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
            runtime.set_app_handle(handle.clone());
            let exit_gate = tray::ExitGate::from_app_handle(handle.clone(), runtime.clone());
            let icons = Arc::new(tray::TrayIcons::from_default_window_icon(
                app.default_window_icon().unwrap(),
            ));
            tray::register_tray_refresh_callback(&runtime, handle.clone(), icons.clone());
            let presentation = wm_core::tray::build_tray_presentation(runtime.tray_inputs());
            tray::setup_tray(
                app,
                runtime.clone(),
                exit_gate.clone(),
                icons,
                &presentation,
                runtime.auto_fit_tray_checked(),
            )?;
            std::thread::spawn(move || {
                let shell = Shell {
                    app: handle,
                    runtime,
                    exit_gate,
                };
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let evidence = shell.tray_baseline();
                    (work(&shell), evidence)
                }));
                if !shell.exit_gate.is_exiting() {
                    shell.dispatch(wm_core::tray::MENU_ID_QUIT);
                }
                let _ = result.send(outcome);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("isolated Tauri shell")
}

fn prevent_fixture_exit(code: Option<i32>, complete: bool) -> bool {
    code.is_none() || !complete
}

pub(super) fn run_shell<T: Send + 'static>(
    rt: &crate::runtime::ProductionRuntime,
    work: impl FnOnce(&Shell) -> T + Send + 'static,
) -> (T, &'static str) {
    use crate::tray;

    let (result, received) = std::sync::mpsc::channel();
    let app = build_shell(rt.clone(), work, result);
    let exit_rt = rt.clone();
    let (exited, exit_events) = std::sync::mpsc::channel();
    let status = app.run_return(move |app, event| match event {
        tauri::RunEvent::ExitRequested { code, api, .. }
            if prevent_fixture_exit(code, exit_rt.shutdown_complete()) =>
        {
            api.prevent_exit()
        }
        tauri::RunEvent::Exit => {
            let detached = app.remove_tray_by_id(tray::TRAY_ID).is_some()
                && app.tray_by_id(tray::TRAY_ID).is_none();
            let _ = exited.send(detached);
        }
        _ => {}
    });
    assert_eq!(status, 0);
    assert_eq!(exit_events.try_recv(), Ok(true));
    assert!(exit_events.try_recv().is_err());
    assert!(rt.shutdown_complete());
    let (value, icon) = match received
        .recv_timeout(super::WAIT)
        .expect("fixture supervisor receipt")
    {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error),
    };
    let shell_evidence = icon
        .and_then(|icon| optional_shell_query(move || icon.after_exit()))
        .unwrap_or("unverified");
    assert_ne!(
        shell_evidence, "retained",
        "owned Shell icon or message window retained"
    );
    (value, shell_evidence)
}

#[test]
fn fixture_exit_predicate_matches_pinned_binary_source() {
    let binary = include_str!("../../../main.rs");
    for fragment in [
        "fn should_prevent_exit(code: Option<i32>, complete: bool) -> bool",
        "code.is_none() || !complete",
        "should_prevent_exit(*code, runtime_for_exit.shutdown_complete())",
        "api.prevent_exit()",
        "app_handle.remove_tray_by_id(tray::TRAY_ID)",
    ] {
        assert!(binary.contains(fragment));
    }
    for code in [None, Some(0), Some(1)] {
        assert!(prevent_fixture_exit(code, false));
        assert_eq!(prevent_fixture_exit(code, true), code.is_none());
    }
}
