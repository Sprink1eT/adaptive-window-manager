//! Windows 隔离实测入口（仅在 GitHub 托管 `windows-2025` 且经严格环境守卫校验后运行）。
//! - 隐私红线：UIA 仅读取进程号、控件类型、几何矩形、离屏标记与纵向滚动属性，
//!   绝不读取标题、名称、标识、值、文本、网址、DOM 或任何输入内容。
//! - 归属与生命周期安全：严格使用私有内核 Job Object（`JobObjectBasicProcessIdList`）实时核实进程归属，
//!   绝不使用 Toolhelp32 快照、绝不按缓存 PID 强杀进程、绝不调用 `TerminateProcess`。
//! - 线程模型：主线程保持 STA 泵送消息，UIA 查询在独立 MTA 线程运行，避免 `WM_GETOBJECT` 死锁。

use std::collections::HashSet;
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
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetProcessWindowStation, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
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
    count_document_descendants, count_document_edit_nodes, detect_from_walker_pair,
};
use crate::fixtures::{all_scenarios, evaluate_scenario, ChosenRegion, Verdict, VIEWPORT};
use crate::model::{
    DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TimingBreakdown, TreeSnapshot,
    TreeStats, UnknownReason, UIA_CONTROL_DOCUMENT, UIA_CONTROL_EDIT,
};
use crate::report::{CleanupReport, ProbeReport, RuntimeInfo, ScenarioReport};

const EXPECTED_REPO: &str = "Sprink1eT/adaptive-window-manager";
const EXPECTED_BRANCH: &str = "agy/350-input-anchor";
const HOST_CLASS_NAME: &str = "AwmInputAnchorProbe350Host";

const ENV_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const NAV_TIMEOUT: Duration = Duration::from_secs(8);
const NAV_SETTLE_DELAY: Duration = Duration::from_millis(250);
const UIA_QUERY_DEADLINE: Duration = Duration::from_millis(2500);
const UIA_RETRY_INTERVAL: Duration = Duration::from_millis(350);
const UIA_RETRY_BUDGET: Duration = Duration::from_millis(4500);
const UIA_MAX_ATTEMPTS: usize = 8;
const UIA_MAX_DEPTH: usize = 24;
const UIA_MAX_NODES: usize = 1024;
const CHILD_GRACEFUL_EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_JOB_PIDS: usize = 64;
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
        let _ = writeln!(file, "pid={pid} scope=issue-350-input-anchor-probe");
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

/// 与 `JOBOBJECT_BASIC_PROCESS_ID_LIST` 在 x64 Windows 上布局完全一致的定长栈缓冲。
#[repr(C)]
struct JobProcessIdListBuf {
    number_of_assigned_processes: u32,
    number_of_process_ids_in_list: u32,
    process_id_list: [usize; MAX_JOB_PIDS],
}

impl Default for JobProcessIdListBuf {
    fn default() -> Self {
        Self {
            number_of_assigned_processes: 0,
            number_of_process_ids_in_list: 0,
            process_id_list: [0; MAX_JOB_PIDS],
        }
    }
}

/// 私有内核作业对象：
/// - 同时承担进程归属真相来源（`QueryInformationJobObject(JobObjectBasicProcessIdList)`）
///   与异常退出时的内核兜底清理（`KILL_ON_JOB_CLOSE`），彻底杜绝缓存 PID 复用与手动强杀。
struct ProcessOwnershipJob {
    handle: HANDLE,
}

impl ProcessOwnershipJob {
    fn attach_current_process() -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // 不开启 BREAKAWAY_OK，保证本进程派生的 WebView2 子进程均落在本作业对象内。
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

    /// 读取内核当前记录的作业对象存活进程集合；若缓冲不足或数量不一致则返回 `None` 并停手。
    fn live_pids(&self) -> Option<HashSet<u32>> {
        let mut buf = JobProcessIdListBuf::default();
        unsafe {
            QueryInformationJobObject(
                Some(self.handle),
                JobObjectBasicProcessIdList,
                &mut buf as *mut _ as *mut c_void,
                size_of::<JobProcessIdListBuf>() as u32,
                None,
            )
            .ok()?;
        }
        let assigned = buf.number_of_assigned_processes as usize;
        let listed = buf.number_of_process_ids_in_list as usize;
        if assigned != listed || listed > MAX_JOB_PIDS {
            return None;
        }
        let mut set = HashSet::with_capacity(listed);
        for &raw_pid in &buf.process_id_list[..listed] {
            let pid = u32::try_from(raw_pid).ok()?;
            if pid > 0 {
                set.insert(pid);
            }
        }
        Some(set)
    }

    /// 进程正常返回前留待系统退出时关闭作业句柄，避免提前误杀自身；若仍有未退出子进程将由内核回收。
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
    let exit_job = ProcessOwnershipJob::attach_current_process();
    let job_object_assigned = exit_job.is_some();

    let mut runtime = RuntimeInfo {
        execution_mode: "windows-2025",
        host_available: false,
        runtime_source: "unavailable",
        runtime_hresult: None,
        desktop_preflight_ok,
        dpi_pmv2_ok,
        job_object_assigned,
        job_pid_verification_ok: false,
        owned_pid_count: 1,
        same_window_reused: false,
        runner_image: hosted.runner_image,
        git_head: hosted.git_head,
    };

    // 缺少交互式桌面或私有 Job Object 归属证明时立即停止，不创建宿主窗口。
    if !desktop_preflight_ok || exit_job.is_none() {
        let lock_released = lock.release();
        if let Some(job) = exit_job {
            job.keep_until_process_exit();
        }
        return Ok(build_unavailable_report(
            runtime,
            SnapshotStatus::HostUnavailable,
            UnknownReason::HostUnavailable,
            CleanupReport {
                controller_closed: false,
                host_window_destroyed: true,
                children_exited_gracefully: true,
                temp_profile_removed: true,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }
    let job = exit_job.expect("checked is_some");

    let _com_sta = ComStaGuard::init()?;

    let user_data_dir = hosted
        .runner_temp
        .join(format!("awm-wv2-350-{current_pid}"));
    if user_data_dir.exists() {
        let _ = fs::remove_dir_all(&user_data_dir);
    }
    fs::create_dir_all(&user_data_dir)
        .map_err(|_| "failed to create ephemeral userDataFolder".to_string())?;

    let host_window = HostWindow::create(VIEWPORT.width, VIEWPORT.height)?;
    if !host_window.verify_owned(current_pid) {
        let host_window_destroyed = host_window.destroy_and_verify();
        let children_exited_gracefully =
            wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
        let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(2));
        let lock_released = lock.release();
        job.keep_until_process_exit();
        return Ok(build_unavailable_report(
            runtime,
            SnapshotStatus::OwnershipUnverified,
            UnknownReason::OwnershipUnverified,
            CleanupReport {
                controller_closed: false,
                host_window_destroyed,
                children_exited_gracefully,
                temp_profile_removed,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }

    let (env, runtime_source) = match create_webview2_environment(&user_data_dir) {
        Ok(ok) => ok,
        Err((source, hr)) => {
            runtime.runtime_source = source;
            runtime.runtime_hresult = Some(hr);
            let host_window_destroyed = host_window.destroy_and_verify();
            let children_exited_gracefully =
                wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            job.keep_until_process_exit();
            return Ok(build_unavailable_report(
                runtime,
                SnapshotStatus::HostUnavailable,
                UnknownReason::HostUnavailable,
                CleanupReport {
                    controller_closed: false,
                    host_window_destroyed,
                    children_exited_gracefully,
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
            drop(env);
            let host_window_destroyed = host_window.destroy_and_verify();
            let children_exited_gracefully =
                wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            job.keep_until_process_exit();
            return Ok(build_unavailable_report(
                runtime,
                SnapshotStatus::HostUnavailable,
                UnknownReason::HostUnavailable,
                CleanupReport {
                    controller_closed: false,
                    host_window_destroyed,
                    children_exited_gracefully,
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
            let children_exited_gracefully =
                wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
            let temp_profile_removed =
                remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
            let lock_released = lock.release();
            job.keep_until_process_exit();
            return Ok(build_unavailable_report(
                runtime,
                SnapshotStatus::HostUnavailable,
                UnknownReason::HostUnavailable,
                CleanupReport {
                    controller_closed,
                    host_window_destroyed,
                    children_exited_gracefully,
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
    let initial_job_pids = job.live_pids();
    let ownership_verified = browser_pid_ok
        && initial_job_pids
            .as_ref()
            .is_some_and(|pids| pids.contains(&current_pid) && pids.contains(&browser_pid));
    if !ownership_verified {
        runtime.runtime_hresult = Some(if browser_pid_ok {
            "browser_pid_not_in_job".to_string()
        } else {
            "browser_pid_unavailable".to_string()
        });
        let controller_closed = unsafe { controller.Close().is_ok() };
        drop(webview);
        drop(controller);
        drop(env);
        let host_window_destroyed = host_window.destroy_and_verify();
        let children_exited_gracefully =
            wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
        let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(3));
        let lock_released = lock.release();
        job.keep_until_process_exit();
        return Ok(build_unavailable_report(
            runtime,
            SnapshotStatus::OwnershipUnverified,
            UnknownReason::OwnershipUnverified,
            CleanupReport {
                controller_closed,
                host_window_destroyed,
                children_exited_gracefully,
                temp_profile_removed,
                lock_released,
            },
            total_start.elapsed().as_millis() as u64,
        ));
    }

    runtime.host_available = true;
    runtime.same_window_reused = true;
    runtime.job_pid_verification_ok = true;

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

    let mut max_owned_pids = initial_job_pids.map_or(1, |s| s.len());
    let mut scenario_reports = Vec::new();
    for fixture in all_scenarios() {
        let sc_start = Instant::now();
        while nav_rx.try_recv().is_ok() {}

        let page_wait_start = Instant::now();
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
            let page_wait_ms = page_wait_start.elapsed().as_millis() as u64;
            let outcome = DetectionOutcome::Unknown {
                reason: UnknownReason::QueryTimeout,
                located_input_bounds: None,
            };
            let (chosen_region, verdict, iou) = evaluate_scenario(fixture.expected, &outcome);
            scenario_reports.push(ScenarioReport {
                id: fixture.id,
                expected: fixture.expected,
                snapshot_status: SnapshotStatus::QueryTimeout,
                attempts: 0,
                timing: TimingBreakdown {
                    page_wait_ms,
                    structure_read_ms: 0,
                    retry_wait_ms: 0,
                    detect_us: 0,
                    detect_ms: 0,
                    total_ms: sc_start.elapsed().as_millis() as u64,
                },
                outcome,
                chosen_region,
                verdict,
                iou,
                stats: TreeStats::default(),
            });
            continue;
        }

        pump_messages_for(NAV_SETTLE_DELAY);
        let page_wait_ms = page_wait_start.elapsed().as_millis() as u64;

        let retry_deadline = Instant::now() + UIA_RETRY_BUDGET;
        let mut attempts = 0usize;
        let mut structure_read_ms = 0u64;
        let mut retry_wait_ms = 0u64;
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

            let Some(owned_pids) = job
                .live_pids()
                .filter(|pids| pids.contains(&current_pid) && pids.contains(&browser_pid))
            else {
                last_ctrl = TreeSnapshot {
                    viewport,
                    root: None,
                    status: SnapshotStatus::OwnershipUnverified,
                    elapsed_ms: 0,
                };
                last_raw = None;
                break;
            };
            max_owned_pids = max_owned_pids.max(owned_pids.len());

            let read_start = Instant::now();
            let (ctrl_snap, raw_snap) =
                query_uia_pair_on_mta(host_window.hwnd, screen_rect, owned_pids);
            structure_read_ms += read_start.elapsed().as_millis() as u64;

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
                SnapshotStatus::OwnershipUnverified
                    | SnapshotStatus::QueryTimeout
                    | SnapshotStatus::Truncated
                    | SnapshotStatus::Stale
            ) || raw_snap.as_ref().is_some_and(|s| {
                matches!(
                    s.status,
                    SnapshotStatus::OwnershipUnverified
                        | SnapshotStatus::QueryTimeout
                        | SnapshotStatus::Truncated
                        | SnapshotStatus::Stale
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
            let wait_start = Instant::now();
            pump_messages_for(UIA_RETRY_INTERVAL);
            retry_wait_ms += wait_start.elapsed().as_millis() as u64;
        }

        let detect_start = Instant::now();
        let (outcome, stats, chosen_status) = detect_from_walker_pair(last_ctrl, last_raw);
        let detect_dur = detect_start.elapsed();
        // 核对真值严格发生在检测完成之后。
        let (chosen_region, verdict, iou) = evaluate_scenario(fixture.expected, &outcome);
        scenario_reports.push(ScenarioReport {
            id: fixture.id,
            expected: fixture.expected,
            snapshot_status: chosen_status,
            attempts,
            timing: TimingBreakdown {
                page_wait_ms,
                structure_read_ms,
                retry_wait_ms,
                detect_us: detect_dur.as_micros() as u64,
                detect_ms: detect_dur.as_millis() as u64,
                total_ms: sc_start.elapsed().as_millis() as u64,
            },
            outcome,
            chosen_region,
            verdict,
            iou,
            stats,
        });
    }

    runtime.owned_pid_count = max_owned_pids;

    // 显式关闭控制器并销毁宿主窗口；仅等待作业对象内自建子进程自然退出，绝不按缓存 PID 强杀。
    let _ = unsafe { webview.remove_NavigationCompleted(nav_token) };
    let controller_closed = unsafe { controller.Close().is_ok() };
    drop(webview);
    drop(controller);
    drop(env);
    pump_messages_for(Duration::from_millis(120));

    let host_window_destroyed = host_window.destroy_and_verify();
    let children_exited_gracefully =
        wait_for_job_children_exit(&job, current_pid, CHILD_GRACEFUL_EXIT_TIMEOUT);
    let temp_profile_removed = remove_dir_with_retry(&user_data_dir, Duration::from_secs(5));
    let lock_released = lock.release();

    job.keep_until_process_exit();

    Ok(ProbeReport {
        viewport,
        runtime,
        scenarios: scenario_reports,
        cleanup: CleanupReport {
            controller_closed,
            host_window_destroyed,
            children_exited_gracefully,
            temp_profile_removed,
            lock_released,
        },
        total_elapsed_ms: total_start.elapsed().as_millis() as u64,
    })
}

fn build_unavailable_report(
    runtime: RuntimeInfo,
    status: SnapshotStatus,
    reason: UnknownReason,
    cleanup: CleanupReport,
    total_elapsed_ms: u64,
) -> ProbeReport {
    let scenarios = all_scenarios()
        .into_iter()
        .map(|fixture| ScenarioReport {
            id: fixture.id,
            expected: fixture.expected,
            snapshot_status: status,
            attempts: 0,
            timing: TimingBreakdown::default(),
            outcome: DetectionOutcome::Unknown {
                reason: reason.clone(),
                located_input_bounds: None,
            },
            chosen_region: ChosenRegion::Untested,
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
            if hr.0 as u32 != ERROR_FILE_NOT_FOUND_HR {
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

/// 在独立 MTA 线程执行 UIA 树遍历，主 STA 线程持续泵送消息避免 `WM_GETOBJECT` 死锁。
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
                | SnapshotStatus::Truncated
                | SnapshotStatus::Stale
                | SnapshotStatus::HostUnavailable
        ) {
            return (ctrl_snap, None);
        }

        let ctrl_has_edits = ctrl_snap
            .root
            .as_ref()
            .is_some_and(|r| count_document_edit_nodes(r) > 0);
        let ctrl_has_subpanes = ctrl_snap
            .root
            .as_ref()
            .is_some_and(|r| has_non_edit_subpane_in_doc(viewport, r, false));

        // 仅当 Control 视图已完整且同时包含编辑控件与非编辑面板容器时跳过 Raw 补充遍历；
        // 否则以完全相同的非文本属性与内核 Job Object 归属校验补充只读 RawViewWalker。
        if ctrl_snap.status == SnapshotStatus::Ok && ctrl_has_edits && ctrl_has_subpanes {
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

fn has_non_edit_subpane_in_doc(viewport: Rect, node: &StructuralNode, inside_doc: bool) -> bool {
    let is_subpane = inside_doc
        && node.control_type != UIA_CONTROL_EDIT
        && !node.is_offscreen
        && node.bounds.is_valid()
        && node.bounds.width >= 120
        && node.bounds.height >= 200
        && (node.bounds.width as i64 * 100 <= viewport.width as i64 * 92
            || node.bounds.area() * 100 <= viewport.area() * 88);
    if is_subpane {
        return true;
    }
    let next_inside = inside_doc || node.control_type == UIA_CONTROL_DOCUMENT;
    node.children
        .iter()
        .any(|c| has_non_edit_subpane_in_doc(viewport, c, next_inside))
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

    // 强归属校验：任一节点若不属于内核 Job Object 实时记录的存活 PID 集合，立即中止并整树拒绝。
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

    // 仅查询滚动能力模式，绝不读取标题、名称、值、文本、网址、DOM 或输入内容。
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
    if depth >= UIA_MAX_DEPTH || *visited >= UIA_MAX_NODES {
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

/// 仅通过内核 Job Object 轮询子进程是否已自然退出；若超时仍未退出，交由进程结束时内核清理，绝不手动强杀缓存 PID。
fn wait_for_job_children_exit(
    job: &ProcessOwnershipJob,
    current_pid: u32,
    timeout: Duration,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(pids) = job.live_pids() {
            if pids.iter().all(|&pid| pid == current_pid) {
                return true;
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        pump_messages_for(Duration::from_millis(80));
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
