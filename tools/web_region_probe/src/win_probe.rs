//! Windows 隔离实测入口（仅在 GitHub 托管 `windows-2025` 且经严格环境守卫校验后运行）。
//! - 隐私红线：UIA 仅读取进程号、控件类型、几何矩形、离屏标记与纵向滚动属性，绝不读取任何文本、名称、标识或 DOM。
//! - 线程模型：主线程保持 STA 泵送窗口消息，UIA 查询在独立 MTA 线程执行，避免跨进程消息死锁。
//! - 归属证明：逐节点校验归属进程处于当前进程与自建 WebView2 进程树内，任一异常即整树拒绝并返回未知。

use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
    ICoreWebView2NavigationCompletedEventArgs,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    NavigationCompletedEventHandler,
};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetProcessWindowStation, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, TerminateProcess, WaitForSingleObject,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationScrollPattern,
    IUIAutomationTreeWalker, UIA_ScrollPatternId,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetAncestor, GetClientRect, GetWindowThreadProcessId, IsWindow, PeekMessageW, RegisterClassExW,
    ShowWindow, TranslateMessage, UnregisterClassW, GA_ROOT, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
    WNDCLASSEXW, WS_CAPTION, WS_EX_NOACTIVATE, WS_OVERLAPPED, WS_SYSMENU,
};
use windows_core::{BOOL, HRESULT, PCWSTR};

use crate::detector::{
    count_document_descendants, count_document_scrollable_nodes, detect_from_walker_pair,
};
use crate::fixtures::{all_scenarios, evaluate_scenario, Verdict, VIEWPORT};
use crate::model::{
    DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TreeSnapshot, TreeStats, UnknownReason,
};
use crate::report::{CleanupReport, ProbeReport, RuntimeInfo, ScenarioReport};

const EXPECTED_REPO: &str = "Sprink1eT/adaptive-window-manager";
const EXPECTED_BRANCH: &str = "agy/348-web-regions";
const HOST_CLASS_NAME: &str = "AwmWebRegionProbe348Host";

const ENV_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const NAV_TIMEOUT: Duration = Duration::from_secs(8);
const NAV_SETTLE_DELAY: Duration = Duration::from_millis(250);
const UIA_QUERY_DEADLINE: Duration = Duration::from_millis(2500);
const UIA_RETRY_INTERVAL: Duration = Duration::from_millis(350);
const UIA_RETRY_BUDGET: Duration = Duration::from_millis(4500);
const UIA_MAX_ATTEMPTS: usize = 8;
const UIA_MAX_DEPTH: usize = 24;
const UIA_MAX_NODES: usize = 1024;
const ERROR_FILE_NOT_FOUND_HR: u32 = 0x8007_0002;

struct HostedEnv {
    runner_temp: PathBuf,
    runner_image: Option<String>,
    git_head: Option<String>,
}

/// 严格隔离守卫：拒绝在个人桌面或非本分支 PR 环境中运行。
fn verify_hosted_guard() -> Result<HostedEnv, String> {
    if env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
        return Err("refused: RUNNER_ENVIRONMENT must be github-hosted".to_string());
    }
    if env::var("GITHUB_REPOSITORY").as_deref() != Ok(EXPECTED_REPO) {
        return Err("refused: GITHUB_REPOSITORY mismatch".to_string());
    }
    if env::var("GITHUB_HEAD_REF").as_deref() != Ok(EXPECTED_BRANCH) {
        return Err("refused: GITHUB_HEAD_REF mismatch".to_string());
    }
    if env::var("GITHUB_EVENT_NAME").as_deref() != Ok("pull_request") {
        return Err("refused: GITHUB_EVENT_NAME must be pull_request".to_string());
    }

    let runner_temp = env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .ok_or_else(|| "refused: RUNNER_TEMP missing or not a directory".to_string())?;

    let runner_image = env::var("ImageVersion")
        .ok()
        .map(|v| format!("windows-2025 {v}"));
    // 优先读取显式传入的 PR head commit SHA，避免 pull_request 事件下 GITHUB_SHA 指向合成 merge ref。
    let git_head = env::var("PROBE_HEAD_SHA")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| env::var("GITHUB_SHA").ok());

    Ok(HostedEnv {
        runner_temp,
        runner_image,
        git_head,
    })
}

struct LockFileGuard {
    path: PathBuf,
    released: bool,
}

impl LockFileGuard {
    fn acquire(runner_temp: &Path, pid: u32) -> Result<Self, String> {
        let path = runner_temp.join("awm-spike-measure.lock");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| "failed to acquire exclusive lockfile".to_string())?;
        let _ = writeln!(file, "pid={pid} scope=issue-348-web-region-probe");
        Ok(Self {
            path,
            released: false,
        })
    }

    fn release(mut self) -> bool {
        self.released = true;
        let _ = fs::remove_file(&self.path);
        !self.path.exists()
    }
}

impl Drop for LockFileGuard {
    fn drop(&mut self) {
        if !self.released {
            let _ = fs::remove_file(&self.path);
            self.released = true;
        }
    }
}

struct ComStaGuard {
    initialized: bool,
}

impl ComStaGuard {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self { initialized: true })
        } else {
            Err(format!("CoInitializeEx STA failed: {}", format_hr(hr)))
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

/// 将当前进程绑定到 `KILL_ON_JOB_CLOSE` 作业对象：
/// 即使测试超时或异常中止，操作系统也会回收全部 WebView2 子进程；正常退出时留待进程结束交由内核关闭句柄，避免提前误杀自身。
struct ProcessExitJob {
    handle: HANDLE,
}

impl ProcessExitJob {
    fn attach_current_process() -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok();
            if !set_ok {
                let _ = CloseHandle(job);
                return None;
            }
            if AssignProcessToJobObject(job, GetCurrentProcess()).is_err() {
                let _ = CloseHandle(job);
                return None;
            }
            Some(Self { handle: job })
        }
    }

    /// 进程正常返回前放弃显式 `CloseHandle`，交由 Windows 在本进程退出时统一清理作业对象及其余子进程。
    fn keep_until_process_exit(self) {
        let _ = self.handle;
        std::mem::forget(self);
    }
}

struct HostWindow {
    hwnd: HWND,
    hinstance: HINSTANCE,
    class_wide: Vec<u16>,
    destroyed: bool,
}

impl HostWindow {
    fn create(client_width: i32, client_height: i32) -> Result<Self, String> {
        let hmodule = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map_err(|e| format!("GetModuleHandleW failed: {}", format_hr(e.code())))?;
        let hinstance = HINSTANCE::from(hmodule);
        let class_wide = to_wide_null(HOST_CLASS_NAME);

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR::from_raw(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            return Err("RegisterClassExW failed".to_string());
        }

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex_style = WS_EX_NOACTIVATE;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client_width,
            bottom: client_height,
        };
        if let Err(err) = unsafe { AdjustWindowRectEx(&mut rect, style, false, ex_style) } {
            let _ =
                unsafe { UnregisterClassW(PCWSTR::from_raw(class_wide.as_ptr()), Some(hinstance)) };
            return Err(format!(
                "AdjustWindowRectEx failed: {}",
                format_hr(err.code())
            ));
        }

        let outer_w = rect.right - rect.left;
        let outer_h = rect.bottom - rect.top;
        let hwnd = match unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR::from_raw(class_wide.as_ptr()),
                PCWSTR::null(),
                style,
                40,
                40,
                outer_w,
                outer_h,
                None,
                None,
                Some(hinstance),
                None,
            )
        } {
            Ok(h) => h,
            Err(err) => {
                let _ = unsafe {
                    UnregisterClassW(PCWSTR::from_raw(class_wide.as_ptr()), Some(hinstance))
                };
                return Err(format!("CreateWindowExW failed: {}", format_hr(err.code())));
            }
        };

        // 不激活、不抢焦点、后续全程不移动宿主窗口。
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        pump_messages_for(Duration::from_millis(80));

        Ok(Self {
            hwnd,
            hinstance,
            class_wide,
            destroyed: false,
        })
    }

    fn verify_owned(&self, expected_pid: u32) -> bool {
        unsafe {
            if !IsWindow(Some(self.hwnd)).as_bool() {
                return false;
            }
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(self.hwnd, Some(&mut pid));
            if pid != expected_pid {
                return false;
            }
            GetAncestor(self.hwnd, GA_ROOT) == self.hwnd
        }
    }

    fn client_screen_rect(&self) -> Result<Rect, String> {
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc)
                .map_err(|e| format!("GetClientRect failed: {}", format_hr(e.code())))?;
            let mut tl = POINT {
                x: rc.left,
                y: rc.top,
            };
            let mut br = POINT {
                x: rc.right,
                y: rc.bottom,
            };
            if !ClientToScreen(self.hwnd, &mut tl).as_bool()
                || !ClientToScreen(self.hwnd, &mut br).as_bool()
            {
                return Err("ClientToScreen failed".to_string());
            }
            Ok(Rect {
                x: tl.x,
                y: tl.y,
                width: br.x - tl.x,
                height: br.y - tl.y,
            })
        }
    }

    fn destroy_and_verify(mut self) -> bool {
        self.destroyed = true;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            pump_messages_for(Duration::from_millis(60));
            let gone = !IsWindow(Some(self.hwnd)).as_bool();
            let _ = UnregisterClassW(
                PCWSTR::from_raw(self.class_wide.as_ptr()),
                Some(self.hinstance),
            );
            gone
        }
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        if !self.destroyed {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
                let _ = UnregisterClassW(
                    PCWSTR::from_raw(self.class_wide.as_ptr()),
                    Some(self.hinstance),
                );
            }
            self.destroyed = true;
        }
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 在 GitHub 托管 Windows 虚拟机上运行完整隔离探测。
pub fn run_windows_probe() -> Result<ProbeReport, String> {
    let total_start = Instant::now();
    let hosted = verify_hosted_guard()?;
    let current_pid = unsafe { GetCurrentProcessId() };
    let lock = LockFileGuard::acquire(&hosted.runner_temp, current_pid)?;

    let dpi_pmv2_ok = unsafe {
        !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            .0
            .is_null()
    };
    let desktop_preflight_ok = check_interactive_desktop();
    let exit_job = ProcessExitJob::attach_current_process();
    let job_object_assigned = exit_job.is_some();

    let mut runtime = RuntimeInfo {
        execution_mode: "windows-2025",
        host_available: false,
        runtime_source: "unavailable",
        runtime_hresult: None,
        desktop_preflight_ok,
        dpi_pmv2_ok,
        job_object_assigned,
        owned_pid_count: 1,
        same_window_reused: false,
        runner_image: hosted.runner_image,
        git_head: hosted.git_head,
    };

    if !desktop_preflight_ok {
        let lock_released = lock.release();
        if let Some(job) = exit_job {
            job.keep_until_process_exit();
        }
        return Ok(build_unavailable_report(
            runtime,
            CleanupReport {
                controller_closed: false,
                host_window_destroyed: true,
                temp_profile_removed: true,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }

    let _com_sta = ComStaGuard::init()?;

    let user_data_dir = hosted
        .runner_temp
        .join(format!("awm-wv2-348-{current_pid}"));
    if user_data_dir.exists() {
        let _ = fs::remove_dir_all(&user_data_dir);
    }
    fs::create_dir_all(&user_data_dir)
        .map_err(|_| "failed to create ephemeral userDataFolder".to_string())?;

    let host_window = HostWindow::create(VIEWPORT.width, VIEWPORT.height)?;
    if !host_window.verify_owned(current_pid) {
        let host_window_destroyed = host_window.destroy_and_verify();
        let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(2));
        let lock_released = lock.release();
        if let Some(job) = exit_job {
            job.keep_until_process_exit();
        }
        return Ok(build_unavailable_report(
            runtime,
            CleanupReport {
                controller_closed: false,
                host_window_destroyed,
                temp_profile_removed,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }

    let env_result = create_webview2_environment(&user_data_dir);
    let (env, runtime_source) = match env_result {
        Ok(ok) => ok,
        Err((source, hr)) => {
            runtime.runtime_source = source;
            runtime.runtime_hresult = Some(hr);
            let host_window_destroyed = host_window.destroy_and_verify();
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            if let Some(job) = exit_job {
                job.keep_until_process_exit();
            }
            return Ok(build_unavailable_report(
                runtime,
                CleanupReport {
                    controller_closed: false,
                    host_window_destroyed,
                    temp_profile_removed,
                    lock_released,
                },
                total_start.elapsed().as_millis() as u64,
            ));
        }
    };
    runtime.runtime_source = runtime_source;

    let controller = match create_webview2_controller(&env, host_window.hwnd) {
        Ok(c) => c,
        Err(hr) => {
            runtime.runtime_hresult = Some(hr);
            let host_window_destroyed = host_window.destroy_and_verify();
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            if let Some(job) = exit_job {
                job.keep_until_process_exit();
            }
            return Ok(build_unavailable_report(
                runtime,
                CleanupReport {
                    controller_closed: false,
                    host_window_destroyed,
                    temp_profile_removed,
                    lock_released,
                },
                total_start.elapsed().as_millis() as u64,
            ));
        }
    };

    let client_screen = host_window.client_screen_rect()?;
    let viewport = Rect {
        x: 0,
        y: 0,
        width: client_screen.width,
        height: client_screen.height,
    };

    unsafe {
        let _ = controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: viewport.width,
            bottom: viewport.height,
        });
        let _ = controller.SetIsVisible(true);
    }

    let webview = match unsafe { controller.CoreWebView2() } {
        Ok(wv) => wv,
        Err(err) => {
            runtime.runtime_hresult = Some(format_hr(err.code()));
            let controller_closed = unsafe { controller.Close().is_ok() };
            drop(controller);
            drop(env);
            let host_window_destroyed = host_window.destroy_and_verify();
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            if let Some(job) = exit_job {
                job.keep_until_process_exit();
            }
            return Ok(build_unavailable_report(
                runtime,
                CleanupReport {
                    controller_closed,
                    host_window_destroyed,
                    temp_profile_removed,
                    lock_released,
                },
                total_start.elapsed().as_millis() as u64,
            ));
        }
    };

    let mut browser_pid = 0u32;
    let browser_pid_ok =
        unsafe { webview.BrowserProcessId(&mut browser_pid).is_ok() } && browser_pid > 0;
    if !browser_pid_ok {
        runtime.runtime_hresult = Some("browser_pid_unavailable".to_string());
        let controller_closed = unsafe { controller.Close().is_ok() };
        drop(webview);
        drop(controller);
        drop(env);
        let host_window_destroyed = host_window.destroy_and_verify();
        let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
        let lock_released = lock.release();
        if let Some(job) = exit_job {
            job.keep_until_process_exit();
        }
        return Ok(build_unavailable_report(
            runtime,
            CleanupReport {
                controller_closed,
                host_window_destroyed,
                temp_profile_removed,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }

    runtime.host_available = true;
    runtime.same_window_reused = true;

    let (nav_tx, nav_rx) = mpsc::channel::<bool>();
    let nav_handler = NavigationCompletedEventHandler::create(Box::new(
        move |_sender: Option<ICoreWebView2>,
              args: Option<ICoreWebView2NavigationCompletedEventArgs>| {
            let mut ok = BOOL(0);
            if let Some(a) = args {
                let _ = unsafe { a.IsSuccess(&mut ok) };
            }
            let _ = nav_tx.send(ok.as_bool());
            Ok(())
        },
    ));
    let mut nav_token = 0i64;
    unsafe { webview.add_NavigationCompleted(&nav_handler, &mut nav_token) }
        .map_err(|e| format!("add_NavigationCompleted failed: {}", format_hr(e.code())))?;

    let mut max_owned_pids = 1usize;
    let mut scenario_reports = Vec::new();
    for fixture in all_scenarios() {
        let sc_start = Instant::now();
        while nav_rx.try_recv().is_ok() {}

        let html_wide = to_wide_null(&fixture.html);
        let nav_started = unsafe {
            webview
                .NavigateToString(PCWSTR::from_raw(html_wide.as_ptr()))
                .is_ok()
        };
        let nav_ok = nav_started
            && wait_with_pump_timeout(&nav_rx, NAV_TIMEOUT)
                .ok()
                .unwrap_or(false);

        if !nav_ok {
            let outcome = DetectionOutcome::Unknown(UnknownReason::QueryTimeout);
            let (verdict, iou) = evaluate_scenario(fixture.expected, &outcome);
            scenario_reports.push(ScenarioReport {
                id: fixture.id,
                expected: fixture.expected,
                snapshot_status: SnapshotStatus::QueryTimeout,
                attempts: 0,
                elapsed_ms: sc_start.elapsed().as_millis() as u64,
                outcome,
                verdict,
                iou,
                stats: TreeStats::default(),
            });
            continue;
        }

        pump_messages_for(NAV_SETTLE_DELAY);

        // 在同一窗口中执行标准 UIA 查询；以 Document (50030) 内部后代数为准重试，避免被 14 个原生外壳节点误判为已展开。
        let retry_deadline = Instant::now() + UIA_RETRY_BUDGET;
        let mut attempts = 0usize;
        let mut last_ctrl = TreeSnapshot {
            viewport,
            root: None,
            status: SnapshotStatus::EmptyTree,
            elapsed_ms: 0,
        };
        let mut last_raw: Option<TreeSnapshot> = None;

        while attempts < UIA_MAX_ATTEMPTS {
            attempts += 1;
            if !host_window.verify_owned(current_pid) {
                last_ctrl = TreeSnapshot {
                    viewport,
                    root: None,
                    status: SnapshotStatus::OwnershipUnverified,
                    elapsed_ms: 0,
                };
                last_raw = None;
                break;
            }

            let screen_rect = match host_window.client_screen_rect() {
                Ok(r) if r.is_valid() => r,
                _ => {
                    last_ctrl = TreeSnapshot {
                        viewport,
                        root: None,
                        status: SnapshotStatus::OwnershipUnverified,
                        elapsed_ms: 0,
                    };
                    last_raw = None;
                    break;
                }
            };

            let owned_pids = collect_owned_pids(current_pid, browser_pid);
            max_owned_pids = max_owned_pids.max(owned_pids.len());

            let (ctrl_snap, raw_snap) =
                query_uia_pair_on_mta(host_window.hwnd, screen_rect, owned_pids);
            let ctrl_doc_desc = ctrl_snap
                .root
                .as_ref()
                .map_or(0, count_document_descendants);
            let raw_doc_desc = raw_snap
                .as_ref()
                .and_then(|s| s.root.as_ref())
                .map_or(0, count_document_descendants);
            let best_doc_desc = ctrl_doc_desc.max(raw_doc_desc);

            let abort_retry = matches!(
                ctrl_snap.status,
                SnapshotStatus::OwnershipUnverified | SnapshotStatus::QueryTimeout
            ) || raw_snap.as_ref().is_some_and(|s| {
                matches!(
                    s.status,
                    SnapshotStatus::OwnershipUnverified | SnapshotStatus::QueryTimeout
                )
            });

            last_ctrl = ctrl_snap;
            last_raw = raw_snap;

            if abort_retry
                || best_doc_desc > 0
                || Instant::now() >= retry_deadline
                || attempts >= UIA_MAX_ATTEMPTS
            {
                break;
            }
            pump_messages_for(UIA_RETRY_INTERVAL);
        }

        let (outcome, stats, chosen_status) = detect_from_walker_pair(last_ctrl, last_raw);
        // 核对真值严格发生在检测完成之后。
        let (verdict, iou) = evaluate_scenario(fixture.expected, &outcome);
        scenario_reports.push(ScenarioReport {
            id: fixture.id,
            expected: fixture.expected,
            snapshot_status: chosen_status,
            attempts,
            elapsed_ms: sc_start.elapsed().as_millis() as u64,
            outcome,
            verdict,
            iou,
            stats,
        });
    }

    runtime.owned_pid_count = max_owned_pids;

    // 显式关闭控制器、销毁宿主窗口、回收自建子进程并清理临时配置与独占锁。
    let _ = unsafe { webview.remove_NavigationCompleted(nav_token) };
    let controller_closed = unsafe { controller.Close().is_ok() };
    drop(webview);
    drop(controller);
    drop(env);
    pump_messages_for(Duration::from_millis(120));

    let host_window_destroyed = host_window.destroy_and_verify();
    wait_and_cleanup_owned_children(current_pid, browser_pid);
    let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(5));
    let lock_released = lock.release();

    if let Some(job) = exit_job {
        job.keep_until_process_exit();
    }

    Ok(ProbeReport {
        viewport,
        runtime,
        scenarios: scenario_reports,
        cleanup: CleanupReport {
            controller_closed,
            host_window_destroyed,
            temp_profile_removed,
            lock_released,
        },
        total_elapsed_ms: total_start.elapsed().as_millis() as u64,
    })
}

fn build_unavailable_report(
    runtime: RuntimeInfo,
    cleanup: CleanupReport,
    total_elapsed_ms: u64,
) -> ProbeReport {
    let scenarios = all_scenarios()
        .into_iter()
        .map(|fixture| ScenarioReport {
            id: fixture.id,
            expected: fixture.expected,
            snapshot_status: SnapshotStatus::HostUnavailable,
            attempts: 0,
            elapsed_ms: 0,
            outcome: DetectionOutcome::Unknown(UnknownReason::HostUnavailable),
            verdict: Verdict::Untested,
            iou: None,
            stats: TreeStats::default(),
        })
        .collect();

    ProbeReport {
        viewport: VIEWPORT,
        runtime,
        scenarios,
        cleanup,
        total_elapsed_ms,
    }
}

/// 核实交互式桌面处于 `WinSta0` + `Default`，防止在无桌面会话中盲测。
fn check_interactive_desktop() -> bool {
    unsafe {
        let Ok(winsta) = GetProcessWindowStation() else {
            return false;
        };
        let winsta_name = query_user_object_name(HANDLE(winsta.0));
        if !winsta_name
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("WinSta0"))
        {
            return false;
        }

        let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
        else {
            return false;
        };
        let desk_name = query_user_object_name(HANDLE(desk.0));
        let _ = CloseDesktop(desk);
        desk_name
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("Default"))
    }
}

unsafe fn query_user_object_name(handle: HANDLE) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut needed = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut c_void),
            (buf.len() * 2) as u32,
            Some(&mut needed),
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..nul_pos]).ok()
}

/// 先尝试系统 Evergreen WebView2；若返回文件未找到，则按序回退扫描已安装 EdgeWebView / Edge 版本目录。
fn create_webview2_environment(
    user_data_dir: &Path,
) -> Result<(ICoreWebView2Environment, &'static str), (&'static str, String)> {
    match try_create_env_with_folder(None, user_data_dir) {
        Ok(env) => return Ok((env, "evergreen")),
        Err(hr) => {
            let hr_code = hr.0 as u32;
            if hr_code != ERROR_FILE_NOT_FOUND_HR {
                return Err(("evergreen", format_hr(hr)));
            }
        }
    }

    let mut last_hr = HRESULT(ERROR_FILE_NOT_FOUND_HR as i32);
    for (source_label, base_rel, exe_name) in [
        (
            "edge_webview_dir",
            r"Microsoft\EdgeWebView\Application",
            "msedgewebview2.exe",
        ),
        ("edge_dir", r"Microsoft\Edge\Application", "msedge.exe"),
    ] {
        if let Some(dir) = find_edge_version_dir(base_rel, exe_name) {
            match try_create_env_with_folder(Some(&dir), user_data_dir) {
                Ok(env) => return Ok((env, source_label)),
                Err(hr) => last_hr = hr,
            }
        }
    }

    Err(("unavailable", format_hr(last_hr)))
}

fn find_edge_version_dir(base_rel: &str, exe_name: &str) -> Option<PathBuf> {
    let pf86 = env::var_os("ProgramFiles(x86)").or_else(|| env::var_os("ProgramFiles"))?;
    let root = PathBuf::from(pf86).join(base_rel);
    let entries = fs::read_dir(&root).ok()?;
    let mut versions: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || !path.join(exe_name).is_file() {
            continue;
        }
        let name = entry.file_name();
        let parts: Option<Vec<u32>> = name
            .to_string_lossy()
            .split('.')
            .map(|p| p.parse::<u32>().ok())
            .collect();
        if let Some(ver) = parts {
            if !ver.is_empty() {
                versions.push((ver, path));
            }
        }
    }
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    versions.into_iter().next().map(|(_, p)| p)
}

fn try_create_env_with_folder(
    browser_folder: Option<&Path>,
    user_data_dir: &Path,
) -> Result<ICoreWebView2Environment, HRESULT> {
    let user_data_wide = to_wide_null(&user_data_dir.to_string_lossy());
    let browser_wide = browser_folder.map(|p| to_wide_null(&p.to_string_lossy()));
    let browser_pcwstr = browser_wide
        .as_ref()
        .map_or_else(PCWSTR::null, |w| PCWSTR::from_raw(w.as_ptr()));

    let (tx, rx) = mpsc::channel::<Result<ICoreWebView2Environment, HRESULT>>();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |res: windows_core::Result<()>, env: Option<ICoreWebView2Environment>| {
            let outcome = match (res, env) {
                (Ok(()), Some(e)) => Ok(e),
                (Err(e), _) => Err(e.code()),
                (Ok(()), None) => Err(HRESULT(-1)),
            };
            let _ = tx.send(outcome);
            Ok(())
        },
    ));

    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            browser_pcwstr,
            PCWSTR::from_raw(user_data_wide.as_ptr()),
            None::<&ICoreWebView2EnvironmentOptions>,
            &handler,
        )
        .map_err(|e| e.code())?;
    }

    match wait_with_pump_timeout(&rx, ENV_INIT_TIMEOUT) {
        Ok(res) => res,
        Err(()) => Err(HRESULT(0x8007_05B4_u32 as i32)),
    }
}

fn create_webview2_controller(
    env: &ICoreWebView2Environment,
    host_hwnd: HWND,
) -> Result<ICoreWebView2Controller, String> {
    let (tx, rx) = mpsc::channel::<Result<ICoreWebView2Controller, HRESULT>>();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |res: windows_core::Result<()>, ctrl: Option<ICoreWebView2Controller>| {
            let outcome = match (res, ctrl) {
                (Ok(()), Some(c)) => Ok(c),
                (Err(e), _) => Err(e.code()),
                (Ok(()), None) => Err(HRESULT(-1)),
            };
            let _ = tx.send(outcome);
            Ok(())
        },
    ));

    unsafe {
        env.CreateCoreWebView2Controller(host_hwnd, &handler)
            .map_err(|e| format_hr(e.code()))?;
    }

    match wait_with_pump_timeout(&rx, ENV_INIT_TIMEOUT) {
        Ok(Ok(ctrl)) => Ok(ctrl),
        Ok(Err(hr)) => Err(format_hr(hr)),
        Err(()) => Err("0x800705b4".to_string()),
    }
}

/// 收集由当前测试进程与自建 WebView2 浏览器主进程派生的完整子进程 PID 集合。
fn collect_owned_pids(current_pid: u32, browser_pid: u32) -> HashSet<u32> {
    let mut owned = HashSet::new();
    owned.insert(current_pid);
    if browser_pid > 0 {
        owned.insert(browser_pid);
    }

    let parent_map = snapshot_process_parents();
    let mut changed = true;
    while changed {
        changed = false;
        for (&pid, &ppid) in &parent_map {
            if owned.contains(&ppid) && owned.insert(pid) {
                changed = true;
            }
        }
    }
    owned
}

fn snapshot_process_parents() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
}

/// 在独立 MTA 线程执行 UIA 树遍历（优先 `ControlViewWalker`，文档子树为空或无可滚动节点时补充只读 `RawViewWalker`），
/// 同时主 STA 线程持续泵送消息，避免 `WM_GETOBJECT` 死锁。
fn query_uia_pair_on_mta(
    host_hwnd: HWND,
    client_screen: Rect,
    owned_pids: HashSet<u32>,
) -> (TreeSnapshot, Option<TreeSnapshot>) {
    let start = Instant::now();
    let viewport = Rect {
        x: 0,
        y: 0,
        width: client_screen.width,
        height: client_screen.height,
    };
    let hwnd_raw = host_hwnd.0 as isize;
    let (tx, rx) = mpsc::channel::<(TreeSnapshot, Option<TreeSnapshot>)>();

    thread::spawn(move || {
        let pair = run_mta_uia_pair_walk(hwnd_raw, client_screen, &owned_pids);
        let _ = tx.send(pair);
    });

    // 最多可能连续执行 Control 与 Raw 两次受限遍历，因此 MTA 总等待上限按双倍查询预算加余量收敛。
    match wait_with_pump_timeout(&rx, UIA_QUERY_DEADLINE * 2 + Duration::from_millis(300)) {
        Ok((mut ctrl, raw)) => {
            ctrl.elapsed_ms = start.elapsed().as_millis() as u64;
            (ctrl, raw)
        }
        Err(()) => (
            TreeSnapshot {
                viewport,
                root: None,
                status: SnapshotStatus::QueryTimeout,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            None,
        ),
    }
}

fn run_mta_uia_pair_walk(
    hwnd_raw: isize,
    client_screen: Rect,
    owned_pids: &HashSet<u32>,
) -> (TreeSnapshot, Option<TreeSnapshot>) {
    let viewport = Rect {
        x: 0,
        y: 0,
        width: client_screen.width,
        height: client_screen.height,
    };
    let start = Instant::now();

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if !hr.is_ok() {
        return (
            TreeSnapshot {
                viewport,
                root: None,
                status: SnapshotStatus::HostUnavailable,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            None,
        );
    }

    let result = (|| -> (TreeSnapshot, Option<TreeSnapshot>) {
        let automation: IUIAutomation =
            match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                Ok(a) => a,
                Err(_) => {
                    return (
                        TreeSnapshot {
                            viewport,
                            root: None,
                            status: SnapshotStatus::HostUnavailable,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        },
                        None,
                    );
                }
            };
        let root_elem = match unsafe { automation.ElementFromHandle(HWND(hwnd_raw as *mut c_void)) }
        {
            Ok(e) => e,
            Err(_) => {
                return (
                    TreeSnapshot {
                        viewport,
                        root: None,
                        status: SnapshotStatus::EmptyTree,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                    },
                    None,
                );
            }
        };

        let ctrl_walker = match unsafe { automation.ControlViewWalker() } {
            Ok(w) => w,
            Err(_) => {
                return (
                    TreeSnapshot {
                        viewport,
                        root: None,
                        status: SnapshotStatus::HostUnavailable,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                    },
                    None,
                );
            }
        };

        let ctrl_snap = walk_with_tree_walker(
            &ctrl_walker,
            &root_elem,
            viewport,
            client_screen,
            owned_pids,
        );

        if matches!(
            ctrl_snap.status,
            SnapshotStatus::OwnershipUnverified
                | SnapshotStatus::QueryTimeout
                | SnapshotStatus::HostUnavailable
        ) {
            return (ctrl_snap, None);
        }

        let ctrl_doc_desc = ctrl_snap
            .root
            .as_ref()
            .map_or(0, count_document_descendants);
        let ctrl_doc_scroll = ctrl_snap
            .root
            .as_ref()
            .map_or(0, count_document_scrollable_nodes);

        // 若 Control 视图在 Document 下已找到可滚动节点，直接返回；否则用完全相同的非文本只读属性与归属校验补充查询 RawViewWalker。
        if ctrl_doc_desc > 0 && ctrl_doc_scroll > 0 {
            return (ctrl_snap, None);
        }

        let raw_snap = match unsafe { automation.RawViewWalker() } {
            Ok(raw_walker) => Some(walk_with_tree_walker(
                &raw_walker,
                &root_elem,
                viewport,
                client_screen,
                owned_pids,
            )),
            Err(_) => None,
        };

        (ctrl_snap, raw_snap)
    })();

    unsafe { CoUninitialize() };
    result
}

fn walk_with_tree_walker(
    walker: &IUIAutomationTreeWalker,
    root_elem: &IUIAutomationElement,
    viewport: Rect,
    client_screen: Rect,
    owned_pids: &HashSet<u32>,
) -> TreeSnapshot {
    let start = Instant::now();
    let deadline = start + UIA_QUERY_DEADLINE;
    let mut visited = 0usize;
    let mut truncated = false;

    match walk_element(
        walker,
        root_elem,
        client_screen,
        owned_pids,
        0,
        deadline,
        &mut visited,
        &mut truncated,
    ) {
        Ok(root_node) => TreeSnapshot {
            viewport,
            root: Some(root_node),
            status: if truncated {
                SnapshotStatus::Truncated
            } else {
                SnapshotStatus::Ok
            },
            elapsed_ms: start.elapsed().as_millis() as u64,
        },
        Err(abort_status) => TreeSnapshot {
            viewport,
            root: None,
            status: abort_status,
            elapsed_ms: start.elapsed().as_millis() as u64,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_element(
    walker: &IUIAutomationTreeWalker,
    elem: &IUIAutomationElement,
    client_screen: Rect,
    owned_pids: &HashSet<u32>,
    depth: usize,
    deadline: Instant,
    visited: &mut usize,
    truncated: &mut bool,
) -> Result<StructuralNode, SnapshotStatus> {
    if Instant::now() > deadline {
        return Err(SnapshotStatus::QueryTimeout);
    }

    // 强归属校验：任一节点若不属于当前自建进程树，立即中止并整树拒绝。
    let pid =
        unsafe { elem.CurrentProcessId() }.map_err(|_| SnapshotStatus::OwnershipUnverified)?;
    if pid <= 0 || !owned_pids.contains(&(pid as u32)) {
        return Err(SnapshotStatus::OwnershipUnverified);
    }

    *visited += 1;

    let control_type = unsafe { elem.CurrentControlType() }
        .map(|ct| ct.0)
        .unwrap_or(0);
    let raw_rect = unsafe { elem.CurrentBoundingRectangle() }.unwrap_or_default();
    let local_bounds = Rect {
        x: raw_rect.left,
        y: raw_rect.top,
        width: raw_rect.right - raw_rect.left,
        height: raw_rect.bottom - raw_rect.top,
    }
    .translate_to_local(client_screen.x, client_screen.y);

    let is_offscreen = unsafe { elem.CurrentIsOffscreen() }
        .map(|b| b.as_bool())
        .unwrap_or(false);

    // 仅查询滚动能力模式，不读取任何文本、名称或页面属性。
    let (vertically_scrollable, vertical_view_size) = match unsafe {
        elem.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
    } {
        Ok(scroll) => {
            let scrollable = unsafe { scroll.CurrentVerticallyScrollable() }
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let view_size = unsafe { scroll.CurrentVerticalViewSize() }.ok();
            (scrollable, view_size)
        }
        Err(_) => (false, None),
    };

    let mut children = Vec::new();
    if depth >= UIA_MAX_DEPTH {
        *truncated = true;
    } else if *visited >= UIA_MAX_NODES {
        *truncated = true;
    } else {
        let mut next_child = match unsafe { walker.GetFirstChildElement(elem) } {
            Ok(c) => Some(c),
            Err(e) if e.code().0 == 0 => None,
            Err(_) => {
                *truncated = true;
                None
            }
        };

        while let Some(child) = next_child {
            if Instant::now() > deadline {
                return Err(SnapshotStatus::QueryTimeout);
            }
            if *visited >= UIA_MAX_NODES {
                *truncated = true;
                break;
            }
            let child_node = walk_element(
                walker,
                &child,
                client_screen,
                owned_pids,
                depth + 1,
                deadline,
                visited,
                truncated,
            )?;
            children.push(child_node);

            next_child = match unsafe { walker.GetNextSiblingElement(&child) } {
                Ok(sib) => Some(sib),
                Err(e) if e.code().0 == 0 => None,
                Err(_) => {
                    *truncated = true;
                    None
                }
            };
        }
    }

    Ok(StructuralNode {
        control_type,
        bounds: local_bounds,
        is_offscreen,
        vertically_scrollable,
        vertical_view_size,
        children,
    })
}

/// 等待自建 WebView2 子进程退出；若宽限期后仍占用配置目录句柄，则仅终止已证实归属的派生子进程。
fn wait_and_cleanup_owned_children(current_pid: u32, browser_pid: u32) {
    if browser_pid > 0 && browser_pid != current_pid {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, browser_pid) {
                let _ = WaitForSingleObject(h, 2000);
                let _ = CloseHandle(h);
            }
        }
    }

    let remaining = collect_owned_pids(current_pid, browser_pid);
    for pid in remaining {
        if pid == current_pid {
            continue;
        }
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                let waited = WaitForSingleObject(h, 100);
                if waited != WAIT_OBJECT_0 {
                    let _ = TerminateProcess(h, 0);
                    let _ = WaitForSingleObject(h, 1000);
                }
                let _ = CloseHandle(h);
            }
        }
    }
}

fn remove_dir_with_retry(path: &Path, timeout: Duration) -> bool {
    if !path.exists() {
        return true;
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::remove_dir_all(path).is_ok() || !path.exists() {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    !path.exists()
}

fn wait_with_pump_timeout<T>(rx: &Receiver<T>, timeout: Duration) -> Result<T, ()> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(val) = rx.try_recv() {
            return Ok(val);
        }
        if Instant::now() >= deadline {
            return Err(());
        }
        pump_pending_messages();
        thread::sleep(Duration::from_millis(10));
    }
}

fn pump_messages_for(duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        pump_pending_messages();
        thread::sleep(Duration::from_millis(10));
    }
}

fn pump_pending_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn format_hr(hr: HRESULT) -> String {
    format!("0x{:08x}", hr.0 as u32)
}
