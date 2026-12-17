//! 仅托管 Windows 专用分支可启动。输出为允许公开的布尔值、计数和耗时。
mod permit;
mod shell_icon;
mod target;

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{OpenThread, WaitForSingleObject, THREAD_SYNCHRONIZE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, HWND_MESSAGE,
};
use wm_core::frame_geometry::Rect;
use wm_win::window_actions::snapshot_monitor_info;
use wm_win::window_observation::{
    ObservationEvent, ObservationSink, ObservedWindow, WindowObservationRuntime,
};
use wm_win::window_snapshot::{FrameBounds, FrameSource, WindowFrame, WindowSnapshot, WindowState};

use crate::ipc::types::UndoPhase;
use crate::runtime::production::{assemble_runtime, AcceptanceWrite};
use crate::runtime::{LaunchMode, ProductionRuntime, StorePort};
use crate::tray;
use permit::Gate;
use shell_icon::{run_shell, Shell};
use target::{ChildTarget, Control, Owned};

const WAIT: Duration = Duration::from_secs(8);
const PRODUCT: &str = "20c2ad5319c7757735c08d6c9a6cc7789e5c9f48";
const MAX_DEADLINE_RECEIPT_MS: u128 = 6800;
const DEMO_CHORD: &str = "Ctrl+Alt+F11";

fn verify_environment() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    assert_eq!(
        std::env::var("GITHUB_REPOSITORY").as_deref(),
        Ok("Sprink1eT/adaptive-window-manager")
    );
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("push"));
    assert_eq!(std::env::var("AWM227_PRODUCT_SHA").as_deref(), Ok(PRODUCT));
    assert_eq!(std::env::var("AWM227_PREFLIGHT").as_deref(), Ok("passed"));
    let harness = std::env::var("GITHUB_SHA").expect("fixture sha");
    assert!(harness.len() == 40 && harness.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        std::env::var("GITHUB_REF").unwrap(),
        format!("refs/heads/test/227-exit-vm/{harness}")
    );
    assert!(wm_win::ensure_and_verify_pm_v2().is_pm_v2_verified());
}

fn root() -> PathBuf {
    let root = std::fs::canonicalize(std::env::var_os("LOCALAPPDATA").unwrap()).unwrap();
    let temp = std::fs::canonicalize(std::env::var_os("RUNNER_TEMP").unwrap()).unwrap();
    assert!(root != temp && root.starts_with(&temp));
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        0,
        "isolated data root"
    );
    root
}

fn wait_until(stage: &'static str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "{stage}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// 保留实际 native 消息窗所属线程的等待句柄，避免把运行时槽清空当作线程已退出。
struct NativeThread {
    handle: usize,
    class: String,
}

impl NativeThread {
    fn capture(kind: &str) -> Self {
        let pid = std::process::id();
        let class = format!("AdaptiveWM_{kind}_{pid}_0");
        let hwnd = message_window(&class).expect("fixture native message window");
        let mut owner = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        assert!(tid != 0 && owner == pid);
        let handle = unsafe { OpenThread(THREAD_SYNCHRONIZE, false, tid) }
            .expect("owned thread wait handle");
        assert_eq!(unsafe { WaitForSingleObject(handle, 0) }, WAIT_TIMEOUT);
        Self {
            handle: handle.0 as usize,
            class,
        }
    }

    fn verify_exit(&self) {
        let handle = HANDLE(self.handle as *mut c_void);
        assert_eq!(unsafe { WaitForSingleObject(handle, 0) }, WAIT_OBJECT_0);
        assert!(message_window(&self.class).is_none());
    }
}

impl Drop for NativeThread {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.handle as *mut c_void)) };
    }
}

fn message_window(class: &str) -> Option<windows::Win32::Foundation::HWND> {
    let name: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
    unsafe { FindWindowExW(HWND_MESSAGE, None, PCWSTR(name.as_ptr()), PCWSTR::null()) }.ok()
}

fn geometry(snapshot: WindowSnapshot) -> FrameBounds {
    match snapshot.frame {
        WindowFrame::Current(frame)
            if snapshot.state == WindowState::Normal && frame.source == FrameSource::Dwm =>
        {
            frame
        }
        _ => panic!("normal DWM and outer rectangle required"),
    }
}

fn same_geometry(before: WindowSnapshot, after: WindowSnapshot) -> bool {
    let (a, b) = (geometry(before), geometry(after));
    before.identity == after.identity
        && a.visible == b.visible
        && a.outer == b.outer
        && before.placement.show_cmd == after.placement.show_cmd
}

fn wait_observation(
    events: &Receiver<ObservationEvent>,
    target: Owned,
) -> (ObservedWindow, String) {
    let deadline = Instant::now() + WAIT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "target observation timeout");
        if let ObservationEvent::NewWindowAppeared {
            window,
            identity,
            app_key,
            ..
        } = events.recv_timeout(remaining).expect("target WinEvent")
        {
            if identity == target.identity {
                assert!(target.still_owned() && window.generation > 0);
                return (
                    window,
                    app_key
                        .expect("same observation app key")
                        .as_str()
                        .to_owned(),
                );
            }
        }
    }
}

struct ObservedSinkCall {
    sink: Arc<dyn ObservationSink>,
    receipts: Sender<ObservationEvent>,
}

impl ObservationSink for ObservedSinkCall {
    fn on_observation(&self, event: &ObservationEvent) {
        self.sink.on_observation(event);
        let _ = self.receipts.send(event.clone());
    }
}

fn normal_runtime(
    root: &Path,
    child_pid: u32,
    permit: Arc<Gate>,
) -> (ProductionRuntime, Receiver<ObservationEvent>) {
    let runtime = assemble_runtime(
        LaunchMode::Normal,
        root,
        Some(child_pid),
        Some(permit.clone()),
    )
    .expect("isolated runtime");
    let (receipts, events) = mpsc::channel();
    runtime.bind_observer(
        Box::new(move |config, sink| {
            if config.watched_process_id != child_pid {
                return Err("fixture observer process".into());
            }
            // 回执证明真实观察到达生产 sink，且回调已经返回。
            WindowObservationRuntime::new(
                config,
                Arc::new(ObservedSinkCall {
                    sink,
                    receipts: receipts.clone(),
                }),
            )
            .map(|observer| {
                Box::new(observer) as Box<dyn crate::runtime::auto_fit::AutoFitObservationHandle>
            })
            .map_err(|error| error.to_string())
        }),
        Some(permit),
    );
    (runtime, events)
}

fn log_text(root: &Path) -> String {
    std::fs::read_to_string(wm_core::log_dir(root).join("adaptive-wm.log")).unwrap_or_default()
}

fn monitor_deadline(
    runtime: ProductionRuntime,
    control: Control,
    root: PathBuf,
) -> (Sender<Instant>, Receiver<u128>) {
    let (started, start) = mpsc::channel::<Instant>();
    let (observed, receipt) = mpsc::channel();
    std::thread::spawn(move || {
        let started_at = start.recv_timeout(WAIT).expect("first quit dispatch");
        let max = Duration::from_millis(MAX_DEADLINE_RECEIPT_MS as u64);
        loop {
            let count = log_text(&root)
                .lines()
                .filter(|line| line.contains("outcome=unconfirmed reason=deadline"))
                .count();
            let elapsed = started_at.elapsed();
            if count != 0 {
                assert_eq!(count, 1);
                assert!((Duration::from_secs(5)..=max).contains(&elapsed));
                assert!(control.valid() && runtime.shutting_down() && !runtime.shutdown_complete());
                let _ = observed.send(elapsed.as_millis());
                break;
            }
            assert!(elapsed < max, "missing deadline report at the shared bound");
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    (started, receipt)
}

fn seed(
    shell: &Shell,
    child: &mut ChildTarget,
    events: &Receiver<ObservationEvent>,
) -> (String, Rect) {
    let probe = child.make("seed");
    child.command("show seed");
    child.expect("shown");
    let (_, app_key) = wait_observation(events, probe);
    let monitor = snapshot_monitor_info(&probe.snapshot()).expect("seed monitor");
    let wanted = Rect {
        x: monitor.work_area.x + 100,
        y: monitor.work_area.y + 90,
        width: 600,
        height: 440,
    };
    shell
        .runtime
        .put_auto_fit_manual_geometry(&wm_store::ManualGeometry {
            app_key: app_key.clone(),
            offset_x: 100,
            offset_y: 90,
            width: 600,
            height: 440,
            dpi: monitor.dpi.expect("seed dpi"),
            monitor_key: monitor.monitor_key,
        })
        .unwrap();
    shell.runtime.seed_auto_fit_policy_from_store();
    (app_key, wanted)
}

struct Fitted {
    target: Owned,
    before: WindowSnapshot,
    observed: ObservedWindow,
}

struct ExitTiming {
    deadline_ms: u128,
    repeated_quit_ms: u128,
}

fn fit(
    shell: &Shell,
    child: &mut ChildTarget,
    events: &Receiver<ObservationEvent>,
    control: Control,
    permit: &Gate,
) -> Fitted {
    let (app_key, wanted) = seed(shell, child, events);
    let target = child.make("target");
    permit.stage(target, control, app_key.clone());
    child.command("show target");
    child.expect("shown");
    let before = target.snapshot();
    assert_ne!(geometry(before).visible, wanted);
    let (observed, detected) = wait_observation(events, target);
    assert_eq!(detected, app_key);
    permit.approve(observed, AcceptanceWrite::Fit);
    wait_until("fit committed and read back", || {
        shell
            .runtime
            .undo_state_ipc()
            .is_ok_and(|state| state.can_undo)
    });
    let fitted = target.snapshot();
    assert_eq!(geometry(fitted).visible, wanted);
    assert_eq!(fitted.placement.show_cmd, before.placement.show_cmd);
    assert_eq!(permit.counts(), (1, 1, 0));
    Fitted {
        target,
        before,
        observed,
    }
}

fn delay_exit_during_restore(
    shell: &Shell,
    child: &mut ChildTarget,
    fitted: &Fitted,
    control: Control,
    permit: &Gate,
    root: &Path,
    events: &Receiver<ObservationEvent>,
) -> ExitTiming {
    let before = geometry(fitted.before).outer;
    child.command(&format!(
        "arm {} {} {} {}",
        before.x, before.y, before.width, before.height
    ));
    child.expect("armed");
    permit.approve(fitted.observed, AcceptanceWrite::Undo);
    let restorer = shell.runtime.clone();
    let (restored, receipt) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = restored.send(restorer.execute_auto_fit_undo_last());
    });
    child.expect("blocked");
    assert_eq!(permit.counts(), (2, 1, 1));
    let generation = shell.runtime.auto_fit_switch().1;
    let (start, deadline_receipt) =
        monitor_deadline(shell.runtime.clone(), control, root.to_path_buf());
    let requested_at = shell.dispatch_signaled(wm_core::tray::MENU_ID_QUIT, Some(start));
    assert!(shell.runtime.shutting_down() && !shell.runtime.shutdown_complete());
    shell.dispatch(tray::MENU_ID_AUTO_FIT);
    let late = child.make("late");
    permit.allow_late_observation_only(late);
    child.command("show late");
    child.expect("shown");
    let late_baseline = late.snapshot();
    let _ = wait_observation(events, late);
    assert_eq!(permit.late_admitted(), 1);
    assert!(shell
        .runtime
        .inner
        .auto_fit
        .worker_tx
        .lock()
        .unwrap()
        .is_some());
    assert!(shell
        .runtime
        .inner
        .auto_fit
        .worker
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|w| !w.is_finished()));
    assert_eq!(shell.runtime.auto_fit_switch().1, generation);
    assert!(shell.runtime.begin_observation(generation).is_none());
    // 延后再次派发退出，区分首次请求的五秒预算和被误续期的预算。
    wait_until("repeat exits while restore is still blocked", || {
        assert!(!shell.runtime.shutdown_complete() && control.valid());
        requested_at.elapsed() >= Duration::from_secs(2)
    });
    let repeated_quit_ms = shell
        .dispatch(wm_core::tray::MENU_ID_QUIT)
        .duration_since(requested_at)
        .as_millis();
    assert!((2000..5000).contains(&repeated_quit_ms));
    let elapsed = deadline_receipt
        .recv_timeout(WAIT)
        .expect("concurrent report timing");
    assert!(elapsed < repeated_quit_ms + 5000);
    assert_eq!(permit.counts(), (2, 1, 1));
    assert!(matches!(receipt.try_recv(), Err(mpsc::TryRecvError::Empty)));
    child.command("release");
    child.expect("released");
    assert_eq!(
        receipt
            .recv_timeout(WAIT)
            .expect("restore returned")
            .expect("restore result")
            .phase,
        UndoPhase::Idle
    );
    assert!(same_geometry(fitted.before, fitted.target.snapshot()));
    assert!(same_geometry(late_baseline, late.snapshot()));
    assert!(control.valid());
    assert_eq!(permit.counts(), (2, 1, 1));
    ExitTiming {
        deadline_ms: elapsed,
        repeated_quit_ms,
    }
}

fn verify_audit(root: &Path, target: WindowSnapshot) {
    let log = log_text(root);
    let id = target.identity.anonymous_log_id();
    for (kind, count) in [("write", 2), ("restore", 1)] {
        let prefix = format!("window {kind} ");
        let owned = format!("window {kind} id={id} ");
        let records: Vec<_> = log
            .lines()
            .filter_map(|line| line.split_once("] ").map(|(_, rest)| rest))
            .filter(|line| line.starts_with(&prefix))
            .collect();
        assert_eq!(records.len(), count);
        assert!(records.iter().all(|line| line.starts_with(&owned)
            && line.ends_with(" outcome=succeeded reason=succeeded")));
    }
    assert_eq!(
        log.lines()
            .filter(|line| line.contains("outcome=unconfirmed reason=deadline"))
            .count(),
        1
    );
}

#[test]
#[ignore = "只在指定 GitHub 托管 Windows VM 运行真实单窗收尾"]
fn vm_exit_normal() {
    verify_environment();
    assert!(std::env::var_os("AWM227_CHILD").is_none());
    let root = root();
    let mut child = ChildTarget::spawn();
    let control_window = child.make("control");
    child.command("show control");
    child.expect("shown");
    let control = Control::capture(control_window);
    let permit = Arc::new(Gate::default());
    let (runtime, events) = normal_runtime(&root, child.pid(), permit.clone());
    runtime.set_auto_fit_authorized(true);
    assert!(!runtime.is_auto_fit_dev_enabled());
    runtime.start().unwrap();
    let audit_root = root.clone();
    let ((mut child, observer, timing, fitted), shell_icon) = run_shell(&runtime, move |shell| {
        shell.dispatch(tray::MENU_ID_AUTO_FIT);
        wait_until("observer startup", || shell.runtime.auto_fit_switch().0);
        let observer = NativeThread::capture("WindowObservation");
        let fitted = fit(shell, &mut child, &events, control, &permit);
        let timing = delay_exit_during_restore(
            shell,
            &mut child,
            &fitted,
            control,
            &permit,
            &audit_root,
            &events,
        );
        permit.close();
        (child, observer, timing, fitted)
    });
    observer.verify_exit();
    assert!(runtime.inner.auto_fit.worker.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.worker_tx.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    verify_audit(&root, fitted.before);
    child.finish();
    assert!(!fitted.target.still_owned());
    let ExitTiming {
        deadline_ms,
        repeated_quit_ms,
    } = timing;
    println!("AWM227_RESULT {{\"mode\":\"normal\",\"deadline_ms\":{deadline_ms},\"repeated_quit_ms\":{repeated_quit_ms},\"fit_calls\":1,\"restore_calls\":1,\"new_calls_after_exit\":0,\"late_event_reached_sink\":true,\"late_observation_gate_rejected\":true,\"late_window_unchanged\":true,\"frames_and_show_cmd\":true,\"fixture_tray_detached\":true,\"shell_icon\":\"{shell_icon}\",\"observer_thread_exited\":true,\"target_process_exited\":true}}");
}

fn demo_bindings() -> wm_store::StoredHotkeyTable {
    use wm_store::HotkeyAction;
    HotkeyAction::ALL
        .into_iter()
        .map(|action| {
            let combo = (action == HotkeyAction::Fit)
                .then(|| wm_core::hotkey::HotkeyCombo::parse(DEMO_CHORD).unwrap());
            (action, combo)
        })
        .collect()
}

#[test]
fn demo_startup_fixture_table_has_only_the_private_chord() {
    let mut store = wm_store::SettingsStore::open_in_memory().unwrap();
    store.set_hotkey_bindings(&demo_bindings()).unwrap();
    let saved = store.get_hotkey_bindings().unwrap();
    let active = crate::runtime::hotkeys::active_binding_table(&saved, LaunchMode::AcceptanceDemo);
    assert_eq!(active.len(), 1);
    assert_eq!(active.get("fit").unwrap().to_config_string(), DEMO_CHORD);
}

#[test]
#[ignore = "只在指定 GitHub 托管 Windows VM 运行真实热键退出检查"]
fn vm_exit_demo() {
    verify_environment();
    assert!(std::env::var_os("AWM227_CHILD").is_none());
    let root = root();
    // 装配运行时前写入专用整表。启动注册只会读取这一条组合。
    let mut database = wm_store::SettingsStore::open(&wm_store::default_db_path(&root)).unwrap();
    let bindings = demo_bindings();
    assert_eq!(database.set_hotkey_bindings(&bindings).unwrap(), bindings);
    drop(database);
    let runtime = assemble_runtime(
        LaunchMode::AcceptanceDemo,
        &root,
        None,
        Some(Arc::new(permit::DenyWrites)),
    )
    .unwrap();
    // 真实热键注册与释放均保留，业务没有工作线程接收按键。
    assert!(runtime.inner.demo_worker.lock().unwrap().is_none());
    assert!(runtime
        .inner
        .hotkeys
        .active_registered()
        .unwrap()
        .is_empty());
    assert_eq!(runtime.inner.store.get_hotkey_bindings().unwrap(), bindings);
    runtime.start().unwrap();
    let actual = runtime.inner.hotkeys.active_registered().unwrap();
    assert_eq!(actual.len(), 1);
    assert_eq!(actual.get("fit").unwrap().to_config_string(), DEMO_CHORD);
    let hotkeys = NativeThread::capture("HotkeyClass");
    let ((), shell_icon) = run_shell(&runtime, |_| ());
    hotkeys.verify_exit();
    assert!(runtime.inner.demo_worker.lock().unwrap().is_none());
    unsafe {
        RegisterHotKey(None, 227, MOD_CONTROL | MOD_ALT, 0x7a).expect("isolated chord available");
        UnregisterHotKey(None, 227).expect("release verifier chord");
    }
    println!("AWM227_RESULT {{\"mode\":\"demo\",\"startup_hotkey_count\":1,\"hotkey_thread_exited\":true,\"hotkey_available\":true,\"fixture_tray_detached\":true,\"shell_icon\":\"{shell_icon}\"}}");
}
