//! #240 临时 Windows VM 对照夹具。只能运行在公开仓库的专用 GitHub-hosted 分支。
//! 真实 WinEvent 只订阅本次启动的助手进程；不访问个人桌面，不注入键鼠或截屏。
use super::super::hotkeys::{HotkeyControl, HotkeyControlError, RebindOutcomeRt, StartupReportRt};
use super::super::{
    production::{assemble_runtime, create_acceptance_runtime},
    LaunchMode, ProductionRuntime,
};
use crate::ipc::types::{HotkeyAction, HotkeyBinding, SetHotkeyBindingsRequest};
use crate::{ipc, tray};
use ipc::auto_fit::{
    AutoFitToastPhase, AutoFitToastSnapshot, UndoAutoFitToastRequest, UndoAutoFitToastResult,
};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tauri::Manager;
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};
use wm_core::frame_geometry::Rect;
use wm_core::hotkey::BindingTable;
use wm_win::window_actions::{snapshot_for_identity, snapshot_monitor_info};
use wm_win::window_observation::ObservationEvent;
use wm_win::window_snapshot::{verify_window_identity, WindowFrame, WindowIdentity};

#[allow(dead_code)]
#[path = "../../../examples/auto_fit_toast_check/ui.rs"]
mod ui;

// 既有自建窗模块的单测依赖该 helper；本次仅调用其建窗、泵与清理。
fn finish_phases(work: impl FnOnce() -> bool, exit: impl FnOnce(i32)) {
    let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(false);
    exit(i32::from(!passed));
}

const WAIT: Duration = Duration::from_secs(12);
fn verify_environment() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    assert_eq!(
        std::env::var("GITHUB_REPOSITORY").as_deref(),
        Ok("Sprink1eT/adaptive-window-manager")
    );
    assert_eq!(
        std::env::var("GITHUB_REF").as_deref(),
        Ok("refs/heads/test/240-windows-vm")
    );
    assert!(matches!(
        std::env::var("VM_240").as_deref(),
        Ok("red" | "green" | "demo-old" | "demo-final")
    ));
    assert!(wm_win::ensure_and_verify_pm_v2().is_pm_v2_verified());
}

#[test]
#[ignore = "仅 VM 夹具的自建窗子进程"]
fn vm_target() {
    verify_environment();
    assert_eq!(std::env::var("VM_240_CHILD").as_deref(), Ok("1"));
    let mut pump = ui::spawn_ui_thread();
    for line in std::io::stdin().lock().lines() {
        if line.unwrap() != "new" {
            break;
        }
        // 普通独立顶层窗口，不能使用已被角色门拒绝的 WS_EX_NOACTIVATE。
        let hwnd = pump.create(0, "STATIC", "", 0x10CF0000, 75, 85, 370, 270);
        assert!(hwnd != 0);
        // 仅限父子管道；不会输送给 Actions 日志。
        println!("owned={hwnd}");
        std::io::stdout().flush().unwrap();
    }
    assert!(pump.stop());
}

struct Targets {
    process: Child,
    channel: BufReader<ChildStdout>,
}
impl Targets {
    fn start() -> Self {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::tests::vm_240::vm_target",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("VM_240_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let channel = BufReader::new(process.stdout.take().unwrap());
        Self { process, channel }
    }

    fn create(&mut self, events: &mpsc::Receiver<ObservationEvent>) -> (WindowIdentity, String) {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "new").unwrap();
        input.flush().unwrap();
        loop {
            let mut response = String::new();
            assert!(
                self.channel.read_line(&mut response).unwrap() > 0,
                "lost target process"
            );
            let Some((_, raw)) = response.trim().rsplit_once("owned=") else {
                continue;
            };
            let handle = HWND(raw.parse::<usize>().unwrap() as *mut _);
            let mut owner = 0;
            assert!(
                unsafe { GetWindowThreadProcessId(handle, Some(&mut owner)) } != 0
                    && owner == self.process.id()
            );
            // 使用同轮真实观察给出的身份，单独核验 HWND/PID/TID/进程创建时刻。
            // 此时产品可能正在移动该窗口，位置快照只能在已签发后独立核对。
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .expect("target WinEvent deadline");
                if let ObservationEvent::NewWindowAppeared {
                    identity, app_key, ..
                } = events
                    .recv_timeout(remaining)
                    .expect("target WinEvent missing")
                {
                    verify_window_identity(handle, &identity).expect("target identity changed");
                    return (
                        identity,
                        app_key
                            .expect("verified target application")
                            .as_str()
                            .to_owned(),
                    );
                }
            }
        }
    }
    fn finish(&mut self) {
        drop(self.process.stdin.take());
        assert!(self.process.wait().unwrap().success());
    }
}
impl Drop for Targets {
    fn drop(&mut self) {
        drop(self.process.stdin.take());
        let _ = self.process.wait();
    }
}

fn rect(identity: &WindowIdentity) -> Rect {
    match snapshot_for_identity(identity).unwrap().frame {
        WindowFrame::Current(frame) => frame.visible,
        _ => panic!("own window not visible"),
    }
}
fn matches_rect(identity: &WindowIdentity, expected: Rect) -> bool {
    wm_core::window_write::classify_readback(expected, rect(identity))
        == wm_core::window_write::ReadbackVerdict::WithinTolerance
}
fn until(tag: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(Instant::now() < deadline, "{tag} did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn main_call<T: Send + 'static>(
    handle: &tauri::AppHandle,
    task: impl FnOnce(&tauri::AppHandle) -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    let app = handle.clone();
    handle
        .run_on_main_thread(move || {
            let _ = tx.send(task(&app));
        })
        .unwrap();
    rx.recv_timeout(WAIT).expect("main dispatch")
}

struct Case {
    rt: ProductionRuntime,
    app: tauri::AppHandle,
    gate: Arc<tray::ExitGate>,
    events: mpsc::Receiver<ObservationEvent>,
    target: Targets,
}
impl Case {
    fn menu(&self, id: &'static str) {
        let rt = self.rt.clone();
        let gate = self.gate.clone();
        main_call(&self.app, move |_| {
            tray::dispatch_tray_menu_event(&rt, &gate, id)
        });
    }
    fn enable(&self) {
        self.menu(tray::MENU_ID_AUTO_FIT);
        until("enable", || {
            self.rt.auto_fit_tray_checked() == Some(true)
                && self.rt.auto_fit_snapshot_ipc().switch_enabled
        });
    }
    fn seed(&mut self) -> (WindowIdentity, Rect, Rect) {
        let (probe, app_key) = self.target.create(&self.events);
        let before = rect(&probe);
        let monitor = snapshot_monitor_info(&snapshot_for_identity(&probe).unwrap()).unwrap();
        let expected = Rect {
            x: monitor.work_area.x + 155,
            y: monitor.work_area.y + 115,
            width: 645,
            height: 425,
        };
        self.rt
            .put_auto_fit_manual_geometry(&wm_store::ManualGeometry {
                app_key,
                offset_x: 155,
                offset_y: 115,
                width: 645,
                height: 425,
                dpi: monitor.dpi.unwrap(),
                monitor_key: monitor.monitor_key,
            })
            .unwrap();
        self.rt.seed_auto_fit_policy_from_store();
        (probe, before, expected)
    }

    // UI 在菜单入口暂驻；工人经真实观察、写前检查、写入、撤销提交、签发后才交错。
    fn collide(
        &mut self,
        seq: u64,
        expected: Rect,
        red: bool,
    ) -> (WindowIdentity, AutoFitToastSnapshot, usize) {
        let (ready, started) = mpsc::channel();
        let (click, go) = mpsc::channel();
        let (complete, elapsed) = mpsc::channel();
        let rt = self.rt.clone();
        let gate = self.gate.clone();
        self.app
            .run_on_main_thread(move || {
                let _ = ready.send(());
                if go.recv_timeout(WAIT).is_err() {
                    return;
                }
                let start = Instant::now();
                tray::dispatch_tray_menu_event(&rt, &gate, tray::MENU_ID_AUTO_FIT);
                let _ = complete.send(start.elapsed());
            })
            .unwrap();
        started.recv_timeout(WAIT).unwrap();
        let (target, _) = self.target.create(&self.events);
        until("actual automatic write and toast issue", || {
            self.rt
                .lock_toast_service()
                .latest()
                .is_some_and(|s| s.toast_seq == seq)
        });
        let issued = Instant::now();
        let snap = self.rt.lock_toast_service().latest().unwrap();
        assert_eq!(snap.phase, AutoFitToastPhase::Shown);
        assert!(matches!(
            self.rt.inner.auto_fit.lifecycle.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        assert!(matches_rect(&target, expected));
        assert_eq!(
            self.rt
                .lock_toast_service()
                .record(&snap.toast_id)
                .bound_group,
            self.rt.lock_undo().latest_group_id().unwrap()
        );
        click.send(()).unwrap();
        let blocked = elapsed.recv_timeout(WAIT).unwrap();
        println!("VM240 stage=menu seq={seq} dispatch_us={} real_write_readback=true lifecycle_busy=true undo_bound=true",blocked.as_micros());
        if red {
            assert!(
                blocked >= Duration::from_millis(4500),
                "old build failed to reproduce"
            );
            return (target, snap, 0);
        }
        assert!(
            blocked < Duration::from_millis(500),
            "menu blocked on lifecycle"
        );
        until("disable", || self.rt.auto_fit_tray_checked() == Some(false));
        until("host visible", || {
            self.app
                .get_webview_window("auto-fit-toast")
                .is_some_and(|v| v.is_visible().unwrap_or(false))
        });
        let view = self.app.get_webview_window("auto-fit-toast").unwrap();
        let hwnd = view.hwnd().unwrap().0 as usize;
        assert!(ui::is_visible(hwnd) && ui::foreground() != hwnd);
        until("active undo button", || {
            let (tx, rx) = mpsc::channel();
            let js = r#"(() => {let card=document.querySelector('.toast-card[role="status"][data-phase="shown"]');let button=card?.querySelector('button:not(:disabled)');return !!button && button.getBoundingClientRect().height>0 && getComputedStyle(card).visibility==='visible' && Number(getComputedStyle(card).opacity)>0})()"#;
            view.eval_with_callback(js, move |r| {
                let _ = tx.send(r == "true");
            })
            .unwrap();
            rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false)
        });
        let latest = self.rt.auto_fit_toast_state_ipc().unwrap();
        assert_eq!(latest.toast_seq, seq);
        assert_eq!(latest.phase, AutoFitToastPhase::Shown);
        println!("VM240 stage=visible seq={seq} issue_observed_to_dom_ms={} visible=true active_undo=true no_activation=true",issued.elapsed().as_millis());
        (target, latest, hwnd)
    }
}

fn undo_request(s: &AutoFitToastSnapshot) -> UndoAutoFitToastRequest {
    UndoAutoFitToastRequest {
        session_id: s.session_id.clone(),
        toast_id: s.toast_id.clone(),
        undo_token: s.undo_token.clone(),
        expected_revision: s.revision,
    }
}

fn run_case(case: &mut Case) {
    until("registered Explorer tray", || {
        main_call(&case.app, |app| {
            app.tray_by_id(tray::TRAY_ID)
                .is_some_and(|t| matches!(t.rect(), Ok(Some(_))))
        })
    });
    assert!(case.app.get_webview_window("auto-fit-toast").is_none());
    case.enable();
    let (probe, before, expected) = case.seed();
    let red = std::env::var("VM_240").unwrap() == "red";
    println!(
        "VM240 stage=setup tray_registered=true cold=true pid_scoped=true isolated=true mode={}",
        if red { "red" } else { "green" }
    );
    let old_generation = case.rt.auto_fit_switch().1;
    let (a, old, first) = case.collide(1, expected, red);
    if red {
        assert!(matches_rect(&probe, before));
        println!("VM240 baseline=expected_timeout");
        return;
    }
    assert!(case.rt.begin_observation(old_generation).is_none());
    case.enable();
    let (b, latest, second) = case.collide(2, expected, false);
    assert!(first != 0 && first == second);
    assert!(
        matches_rect(&probe, before) && matches_rect(&a, expected) && matches_rect(&b, expected)
    );
    assert_eq!(case.rt.undo_state_ipc().unwrap().history_depth, 2);
    let stale = case
        .rt
        .undo_auto_fit_toast_ipc(&undo_request(&old))
        .unwrap()
        .result;
    assert!(matches!(
        stale,
        UndoAutoFitToastResult::Superseded | UndoAutoFitToastResult::StaleState
    ));
    assert_eq!(case.rt.undo_state_ipc().unwrap().history_depth, 2);
    assert_eq!(
        case.rt
            .undo_auto_fit_toast_ipc(&undo_request(&latest))
            .unwrap()
            .result,
        UndoAutoFitToastResult::Undone
    );
    assert!(matches_rect(&a, expected) && matches_rect(&b, before) && matches_rect(&probe, before));
    assert_eq!(case.rt.undo_state_ipc().unwrap().history_depth, 1);
    case.rt.execute_auto_fit_undo_last().unwrap();
    assert!(matches_rect(&a, before) && matches_rect(&b, before) && matches_rect(&probe, before));
    assert_eq!(case.rt.undo_state_ipc().unwrap().history_depth, 0);
    println!("VM240 stage=undo reused=true old_generation_rejected=true stale={stale:?} latest_only=true prior_untouched=true restored=true other_writes=0");
    let start_gen = case.rt.auto_fit_switch().1;
    let rt = case.rt.clone();
    let gate = case.gate.clone();
    main_call(&case.app, move |_| {
        for _ in 0..3 {
            tray::dispatch_tray_menu_event(&rt, &gate, tray::MENU_ID_AUTO_FIT);
        }
    });
    until("toggle burst", || {
        case.rt.auto_fit_switch() == (true, start_gen + 3)
    });
    println!("VM240 stage=toggle burst=3 generation_delta=3 final=enabled");
    assert_ui_rechecks_pause(case);
}

// 将旧通知排入已占用的主线程，再让该线程先提交暂停。以原生托盘应用成功的日志核验顺序。
fn assert_ui_rechecks_pause(case: &Case) {
    let (ready, entered) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    let (done, completed) = mpsc::channel();
    let rt = case.rt.clone();
    let gate = case.gate.clone();
    case.app
        .run_on_main_thread(move || {
            let _ = ready.send(());
            if go.recv_timeout(WAIT).is_err() {
                return;
            }
            tray::dispatch_tray_menu_event(&rt, &gate, wm_core::tray::MENU_ID_TOGGLE_PAUSE);
            let _ = done.send(());
        })
        .unwrap();
    entered.recv_timeout(WAIT).unwrap();
    case.rt.refresh_tray();
    resume.send(()).unwrap();
    completed.recv_timeout(WAIT).unwrap();
    main_call(&case.app, |_| {});
    let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let log = std::fs::read_to_string(wm_core::log_dir(&root).join("adaptive-wm.log")).unwrap();
    let last = log
        .lines()
        .rev()
        .find(|s| s.contains("tray presentation items="))
        .unwrap();
    assert!(
        last.contains("icon=paused paused=true auto_fit=on"),
        "stale tray presentation after pause"
    );
    assert!(case.rt.auto_fit_snapshot_ipc().paused && !case.rt.auto_fit_switch().0);
    case.menu(wm_core::tray::MENU_ID_TOGGLE_PAUSE);
    assert!(case.rt.auto_fit_switch().0);
    println!("VM240 stage=late_refresh native_menu_paused=true checked_preserved=true resume=true");
}

#[test]
#[ignore = "VM Windows 真实消息泵测试，不属于离线套件"]
fn vm_interleaving() {
    verify_environment();
    let root = std::env::temp_dir().join(format!(
        "awm-vm240-{}-{}",
        std::process::id(),
        super::super::logging::now_ms()
    ));
    std::fs::create_dir(&root).unwrap();
    std::env::set_var("LOCALAPPDATA", &root);
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    let target = Targets::start();
    let rt = create_acceptance_runtime(&root, Some(target.process.id())).unwrap();
    rt.start().unwrap();
    let (tx, events) = mpsc::channel();
    rt.set_auto_fit_audit_taps(
        Some(Arc::new(move |e| {
            let _ = tx.send(e.clone());
        })),
        Some(Arc::new(|record| {
            println!(
                "VM240 audit outcome={} reason={} adapted={}",
                record.outcome_kind, record.reason_code, record.adapted
            )
        })),
    );
    let (result, check) = mpsc::channel();
    let app_rt = rt.clone();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(rt.clone())
        .invoke_handler(tauri::generate_handler![
            ipc::commands::ipc_handshake,
            ipc::commands::list_windows,
            ipc::commands::get_undo_state,
            ipc::commands::undo_last,
            ipc::commands::retry_undo,
            ipc::commands::abandon_undo,
            ipc::commands::list_hotkey_bindings,
            ipc::commands::set_hotkey_bindings,
            ipc::commands::get_settings,
            ipc::commands::set_settings,
            ipc::commands::get_auto_fit_state,
            ipc::commands::get_auto_fit_toast_state,
            ipc::commands::undo_auto_fit_toast,
            ipc::commands::set_auto_fit_toast_hold,
            ipc::commands::report_toast_surface_empty,
            ipc::commands::open_main_for_undo
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            app_rt.set_app_handle(handle.clone());
            let gate = tray::ExitGate::from_app_handle(handle.clone(), app_rt.clone());
            let icons = Arc::new(tray::TrayIcons::from_default_window_icon(
                app.default_window_icon().expect("app icon"),
            ));
            tray::register_tray_refresh_callback(&app_rt, handle.clone(), icons.clone());
            let presentation = wm_core::tray::build_tray_presentation(app_rt.tray_inputs());
            tray::setup_tray(
                app,
                app_rt.clone(),
                gate.clone(),
                icons,
                &presentation,
                app_rt.auto_fit_tray_checked(),
            )?;
            std::thread::spawn(move || {
                let mut case = Case {
                    rt: app_rt,
                    app: handle,
                    gate,
                    events,
                    target,
                };
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_case(&mut case);
                    case.target.finish();
                }))
                .is_ok();
                let _ = result.send(ok);
                case.menu(wm_core::tray::MENU_ID_QUIT);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("build Tauri");
    let exit_rt = rt.clone();
    let code = app.run_return(move |app, event| {
        if let tauri::RunEvent::ExitRequested { code, api, .. } = &event {
            if code.is_none() || !exit_rt.shutdown_complete() {
                api.prevent_exit();
            }
        }
        if let tauri::RunEvent::Exit = event {
            let _removed = app.remove_tray_by_id(tray::TRAY_ID);
        }
    });
    assert_eq!(code, 0);
    assert!(rt.shutdown_complete());
    assert!(rt.inner.auto_fit.worker.lock().unwrap().is_none());
    assert!(rt.inner.auto_fit.worker_tx.lock().unwrap().is_none());
    assert!(rt.inner.auto_fit.observation.lock().unwrap().is_none());
    let ok = check.recv_timeout(WAIT).unwrap();
    let log = std::fs::read_to_string(wm_core::log_dir(&root).join("adaptive-wm.log")).unwrap();
    assert!(log.contains("runtime shutdown complete"));
    if ok {
        let expected = if std::env::var("VM_240").unwrap() == "red" {
            1
        } else {
            2
        };
        let writes = log
            .lines()
            .filter(|l| l.contains("auto_fit window="))
            .count();
        assert_eq!(writes, expected);
        println!("VM240 stage=audit expected_auto_fit_writes={expected} observed_auto_fit_writes={writes}");
    }
    // 本次专属空根，关闭数据库并确认所有夹具已退出后再清理。
    drop(rt);
    std::fs::remove_dir_all(&root).expect("clear self-owned temp root");
    assert!(ok);
    println!("VM240 stage=exit joined=true detached=true local_data_clean=true");
}

/// 仅夹具：委托真实 Win32 热键控制，只累计专用 Tauri 消息泵上的同步查询。
struct HotkeyThreadProbe {
    real: Arc<dyn HotkeyControl>,
    ui_thread: std::thread::ThreadId,
    ui_queries: Arc<AtomicUsize>,
}

impl HotkeyControl for HotkeyThreadProbe {
    fn register_startup(
        &self,
        entries: &BindingTable,
    ) -> Result<StartupReportRt, HotkeyControlError> {
        self.real.register_startup(entries)
    }

    fn active_registered(&self) -> Result<BindingTable, HotkeyControlError> {
        if std::thread::current().id() == self.ui_thread {
            self.ui_queries.fetch_add(1, Ordering::SeqCst);
        }
        self.real.active_registered()
    }

    fn rebind_atomic(&self, target: &BindingTable) -> Result<RebindOutcomeRt, HotkeyControlError> {
        self.real.rebind_atomic(target)
    }

    fn restore_snapshot(
        &self,
        snapshot: &BindingTable,
    ) -> Result<RebindOutcomeRt, HotkeyControlError> {
        self.real.restore_snapshot(snapshot)
    }

    fn set_paused(&self, paused: bool) -> Result<(), HotkeyControlError> {
        self.real.set_paused(paused)
    }

    fn shutdown(&self) {
        self.real.shutdown();
    }
}

fn native_presentations(root: &Path) -> Vec<String> {
    std::fs::read_to_string(wm_core::log_dir(root).join("adaptive-wm.log"))
        .expect("isolated native tray log")
        .lines()
        .filter(|line| line.contains("tray presentation items="))
        .map(str::to_owned)
        .collect()
}

fn require_demo_presentation(app: &tauri::AppHandle, root: &Path, after: usize, active: bool) {
    // 同一主线程过屏障后，核对 set_menu/tooltip/icon 均成功后才写的生产日志。
    main_call(app, |_| {});
    until("native tray refresh completed", || {
        let rows = native_presentations(root);
        rows.len() > after
            && rows.last().is_some_and(|row| {
                row.contains(wm_core::tray::MENU_ID_TOGGLE_PAUSE) == active
                    && row.contains("icon=active paused=false auto_fit=hidden")
            })
    });
}

fn run_demo_case(
    rt: &ProductionRuntime,
    app: &tauri::AppHandle,
    root: &Path,
    queries: &AtomicUsize,
) {
    until("registered Explorer tray", || {
        main_call(app, |app| {
            app.tray_by_id(tray::TRAY_ID)
                .is_some_and(|t| matches!(t.rect(), Ok(Some(_))))
        })
    });
    assert!(!rt.inner.hotkeys.active_registered().unwrap().is_empty());
    let before_queries = queries.load(Ordering::SeqCst);
    let before_rows = native_presentations(root).len();
    rt.refresh_tray();
    require_demo_presentation(app, root, before_rows, true);
    let active_queries = queries.load(Ordering::SeqCst) - before_queries;

    let before_queries = queries.load(Ordering::SeqCst);
    let before_rows = native_presentations(root).len();
    rt.set_hotkey_bindings_ipc(&SetHotkeyBindingsRequest {
        bindings: vec![
            HotkeyBinding {
                action: HotkeyAction::Fit,
                chord: None,
            },
            HotkeyBinding {
                action: HotkeyAction::Undo,
                chord: None,
            },
        ],
    })
    .unwrap();
    assert!(rt.inner.hotkeys.active_registered().unwrap().is_empty());
    require_demo_presentation(app, root, before_rows, false);
    let cleared_queries = queries.load(Ordering::SeqCst) - before_queries;

    let mode = std::env::var("VM_240").unwrap();
    println!("VM240 mode={mode} stage=demo_native_refresh active_ui_queries={active_queries} cleared_ui_queries={cleared_queries} active_menu=true cleared_menu=false");
    if mode == "demo-old" {
        assert!(
            active_queries > 0 && cleared_queries > 0,
            "probe must detect old path"
        );
    } else {
        assert_eq!((active_queries, cleared_queries), (0, 0));
    }
}

// 专属空根先于运行时创建；即使探针装配失败，析构顺序也先关闭运行时、再清理。
struct DemoTempRoot(PathBuf);

impl Drop for DemoTempRoot {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.0) {
            Ok(()) => println!("VM240 stage=demo_fallback_cleanup local_data_clean=true"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => eprintln!("VM240 stage=demo_fallback_cleanup local_data_clean=false"),
        }
    }
}

#[test]
#[ignore = "VM Windows 真实托盘与热键消息泵测试，不属于离线套件"]
fn vm_demo_native_refresh() {
    verify_environment();
    assert!(matches!(
        std::env::var("VM_240").as_deref(),
        Ok("demo-old" | "demo-final")
    ));
    let path = std::env::temp_dir().join(format!(
        "awm-vm240-demo-{}-{}",
        std::process::id(),
        super::super::logging::now_ms()
    ));
    std::fs::create_dir(&path).unwrap();
    let root = DemoTempRoot(path);
    std::env::set_var("LOCALAPPDATA", &root.0);
    // 验收模式不授权自动适配；生产基础装配仍使用真实 Win32 热键和存储。
    // 观测器绑定会提前保存 Weak，令 Arc::get_mut 失败；本案不启观察器。
    let mut rt = assemble_runtime(LaunchMode::AcceptanceDemo, &root.0, None).unwrap();
    assert!(!rt.auto_fit_authorized());
    let ui_queries = Arc::new(AtomicUsize::new(0));
    assert_eq!(Arc::strong_count(&rt.inner), 1);
    assert_eq!(Arc::weak_count(&rt.inner), 0);
    let inner = Arc::get_mut(&mut rt.inner).expect("unique assembly before probe setup");
    inner.hotkeys = Arc::new(HotkeyThreadProbe {
        real: inner.hotkeys.clone(),
        ui_thread: std::thread::current().id(),
        ui_queries: ui_queries.clone(),
    });
    rt.start().unwrap();
    let (result, check) = mpsc::channel();
    let app_rt = rt.clone();
    let app_root = root.0.clone();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(rt.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
            let gate = tray::ExitGate::from_app_handle(handle.clone(), app_rt.clone());
            let icons = Arc::new(tray::TrayIcons::from_default_window_icon(
                app.default_window_icon().expect("app icon"),
            ));
            tray::register_tray_refresh_callback(&app_rt, handle.clone(), icons.clone());
            let presentation = wm_core::tray::build_tray_presentation(app_rt.tray_inputs());
            tray::setup_tray(
                app,
                app_rt.clone(),
                gate.clone(),
                icons,
                &presentation,
                None,
            )?;
            std::thread::spawn(move || {
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_demo_case(&app_rt, &handle, &app_root, &ui_queries);
                }))
                .is_ok();
                let _ = result.send(ok);
                main_call(&handle, move |_| {
                    tray::dispatch_tray_menu_event(&app_rt, &gate, wm_core::tray::MENU_ID_QUIT);
                });
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("build Tauri");
    let exit_rt = rt.clone();
    let code = app.run_return(move |app, event| {
        if let tauri::RunEvent::ExitRequested { code, api, .. } = &event {
            if code.is_none() || !exit_rt.shutdown_complete() {
                api.prevent_exit();
            }
        }
        if let tauri::RunEvent::Exit = event {
            let _removed = app.remove_tray_by_id(tray::TRAY_ID);
        }
    });
    assert_eq!(code, 0);
    assert!(rt.shutdown_complete());
    assert!(rt.inner.hotkeys.active_registered().is_err());
    let ok = check.recv_timeout(WAIT).unwrap();
    drop(rt);
    std::fs::remove_dir_all(&root.0).expect("clear self-owned temp root");
    assert!(ok);
    println!(
        "VM240 stage=demo_exit tray_detached=true hotkey_runtime_closed=true local_data_clean=true"
    );
}
