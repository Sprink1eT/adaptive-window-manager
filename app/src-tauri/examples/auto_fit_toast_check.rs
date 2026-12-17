//! #170 Phase 2 隔离验收示例（执行者只编译不运行，主管真机运行）：
//! 驱动真实生产运行时与 Tauri 双窗（main + auto-fit-toast），仅操作本进程自建窗
//! 与隔离临时库，分三阶段机械核对：
//! A 不抢焦点：焦点基线窗保持前台时完成适配签提示，提示显隐全程不夺前台。
//! B 双窗隔离：提示窗可见且非前台；提示快照序列化零 windowId/reasonCode 泄露；
//!   绑定撤销只撤绑定组并恢复原位。
//! C 失败开主窗：销毁靶窗后绑定撤销转常驻失败提示，经最小意图打开并聚焦主窗，
//!   放弃后提示收尾 closed。
//!
//! 现场前置、命令和证据范围见 auto_fit_toast_check/README.md。
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc::{channel, Receiver};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use adaptive_wm::ipc;
#[cfg(windows)]
use adaptive_wm::runtime::auto_fit::AutoFitAuditRecord;
#[cfg(windows)]
use adaptive_wm::runtime::production::create_acceptance_runtime;
#[cfg(windows)]
use adaptive_wm::runtime::ProductionRuntime;
#[cfg(windows)]
use wm_core::frame_geometry::Rect;
#[cfg(windows)]
use wm_win::window_actions::snapshot_for_identity;
#[cfg(windows)]
use wm_win::window_observation::ObservationEvent;
#[cfg(windows)]
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};

#[cfg(windows)]
#[path = "auto_fit_toast_check/phases.rs"]
mod phases;
#[cfg(windows)]
#[path = "auto_fit_toast_check/receipt.rs"]
mod receipt;
#[cfg(windows)]
#[path = "auto_fit_toast_check/receipt_pair.rs"]
mod receipt_pair;
#[cfg(windows)]
#[path = "auto_fit_toast_check/target_style.rs"]
mod target_style;
#[cfg(windows)]
#[path = "auto_fit_toast_check/ui.rs"]
mod ui;

#[cfg(windows)]
use ui::{foreground, is_visible, spawn_ui_thread, UiThread};

#[cfg(windows)]
struct Ctx {
    runtime: ProductionRuntime,
    ui: UiThread,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    failures: Vec<String>,
    permit: Option<(usize, WindowIdentity, u32)>,
    cancelled: Arc<AtomicBool>,
}

#[cfg(windows)]
impl Ctx {
    fn check(&mut self, name: &str, cond: bool, detail: &str) {
        if cond {
            println!("OBSERVED {name}：{detail}");
        } else {
            println!("FAIL {name}：{detail}");
            self.failures.push(format!("{name}:{detail}"));
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn create(
        &mut self,
        ex: u32,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> usize {
        let hwnd = self.ui.create(ex, class, text, style, x, y, w, h);
        assert_ne!(hwnd, 0, "自建靶窗失败");
        hwnd
    }
    fn require_active(&self) {
        assert!(
            !self.cancelled.load(Ordering::Acquire),
            "退出请求已取消本场"
        );
    }

    fn require_quiet(&self) {
        self.require_active();
        if let Some((hwnd, identity, tick)) = self.permit {
            assert!(
                foreground() == hwnd
                    && ui::owned_identity(hwnd) == Some(identity)
                    && ui::last_input_tick() == Some(tick),
                "自建前台或输入基线变化，结束本场"
            );
        }
    }

    fn create_target(&mut self, rect: Rect) -> (usize, WindowSnapshot) {
        self.require_quiet();
        let hwnd = self.create(
            target_style::BUSINESS_EX_STYLE,
            "STATIC",
            "",
            target_style::BUSINESS_STYLE,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
        );
        let expected = ui::owned_identity(hwnd).expect("隐藏业务靶窗核身失败");
        assert!(!is_visible(hwnd), "业务靶窗必须隐藏创建");
        self.require_quiet();
        let baseline = foreground();
        let original = self.ui.show(hwnd, expected).expect("业务靶窗显现回读缺失");
        assert!(foreground() == baseline, "业务靶窗改变了前台");
        self.require_quiet();
        assert!(
            matches!(original.frame, WindowFrame::Current(_)),
            "业务靶窗原始物理框缺失"
        );
        (hwnd, original)
    }
    fn wait_new(&mut self, expected: WindowIdentity) -> (u64, WindowIdentity, String) {
        // 同进程基线窗、WebView 和靶窗共用通道，按完整身份筛选后再读应用键。
        let (serial, app_key) = wait_matching(
            &self.events,
            expected,
            || self.require_quiet(),
            |event| match event {
                ObservationEvent::NewWindowAppeared {
                    window,
                    identity,
                    app_key,
                    ..
                } => Some((identity, (window.window_id.raw(), app_key))),
                _ => None,
            },
        )
        .expect("等待指定靶窗超时或观察通道断开");
        snapshot_for_identity(&expected).expect("观察到的靶窗身份已失效");
        (
            serial,
            expected,
            app_key.expect("应有应用键").as_str().to_owned(),
        )
    }

    fn wait_outcome(&self, serial: u64) -> AutoFitAuditRecord {
        wait_matching(
            &self.outcomes,
            serial,
            || self.require_quiet(),
            |record| Some((record.serial, record)),
        )
        .expect("等待指定靶窗审计超时或通道断开")
    }

    fn wait_adapted(&self, serial: u64) {
        assert!(self.wait_outcome(serial).adapted, "指定靶窗未适配成功");
    }
}

#[cfg(windows)]
fn visible_rect(identity: &WindowIdentity) -> Option<Rect> {
    snapshot_for_identity(identity)
        .ok()
        .and_then(|snap| match snap.frame {
            WindowFrame::Current(frame) => Some(frame.visible),
            WindowFrame::Minimized { .. } => None,
        })
}

#[cfg(windows)]
fn within(actual: Option<Rect>, expected: Rect) -> bool {
    actual.is_some_and(|rect| {
        wm_core::window_write::classify_readback(expected, rect)
            == wm_core::window_write::ReadbackVerdict::WithinTolerance
    })
}

#[cfg(windows)]
fn wait_matching<E, K: Eq, V>(
    events: &Receiver<E>,
    expected: K,
    check: impl Fn(),
    extract: impl Fn(E) -> Option<(K, V)>,
) -> Option<V> {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        // 忽略无关事件不能续期，包括通道一直有数据的情况。
        let left = deadline.checked_duration_since(std::time::Instant::now())?;
        check();
        let event = match events.recv_timeout(left.min(Duration::from_millis(25))) {
            Ok(event) => event,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
        };
        check();
        if let Some((key, value)) = extract(event) {
            if key == expected {
                return Some(value);
            }
        }
    }
}

#[cfg(windows)]
fn finish_phases(work: impl FnOnce() -> Option<bool>, exit: impl FnOnce(i32)) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .ok()
        .flatten();
    exit(result.map_or(2, |passed| i32::from(!passed)));
}

#[cfg(windows)]
fn run_phases(
    handle: tauri::AppHandle<tauri::Wry>,
    runtime: ProductionRuntime,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    mode: receipt::Mode,
    cancelled: Arc<AtomicBool>,
) -> Option<bool> {
    let mut ctx = Ctx {
        runtime,
        ui: spawn_ui_thread(),
        events,
        outcomes,
        failures: Vec::new(),
        permit: None,
        cancelled,
    };
    let completed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let baseline = match mode {
            receipt::Mode::Legacy => phases::focus_baseline(&mut ctx),
            _ => receipt::focus_baseline(&mut ctx, &handle),
        };
        ctx.permit = Some((
            baseline,
            ui::owned_identity(baseline).expect("前台对照窗核身失败"),
            ui::last_input_tick().expect("输入基线不可用"),
        ));
        ctx.require_quiet();
        std::thread::sleep(Duration::from_millis(300));
        ctx.require_quiet();
        let monitor = phases::seed(&mut ctx);
        ctx.require_quiet();
        match mode {
            receipt::Mode::Legacy => {
                phases::adapt_and_undo(&mut ctx, &handle, baseline, &monitor);
                phases::failure_open(&mut ctx, &handle);
            }
            _ => receipt::run(&mut ctx, &handle, baseline, mode),
        }
    }))
    .is_ok();
    ctx.runtime.shutdown();
    ctx.ui
        .stop()
        .then_some(completed && ctx.failures.is_empty() && !ctx.cancelled.load(Ordering::Acquire))
}

#[cfg(windows)]
fn run(mode: receipt::Mode) -> i32 {
    if tauri::is_dev() {
        eprintln!("请使用嵌入本地前端资源的验收构建");
        return 1;
    }
    if !wm_win::dpi::ensure_and_verify_pm_v2()
        .actual_level
        .is_pm_v2()
    {
        eprintln!("不能核实 PMv2，未创建夹具");
        return 1;
    }
    let root_name = format!(
        "AdaptiveWM-auto-fit-toast-check-{}-{}",
        std::process::id(),
        adaptive_wm::runtime::logging::now_ms()
    );
    let Ok(lock) = receipt::RunLock::acquire(&root_name) else {
        eprintln!("未取得独占测量锁；请按现行 .wait 流程排队");
        return 1;
    };
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        eprintln!("超过两分钟，结果未验，保留测量锁供清理核实");
        std::process::exit(1);
    });
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("隔离验收：仅本进程自建窗。请按本场景提示操作。");
    let root = std::env::temp_dir().join(root_name);
    // 只清理本次独占创建的目录，不删除同名历史数据。
    std::fs::create_dir(&root).expect("创建隔离根失败");
    let local_data = root.join("local");
    std::fs::create_dir(&local_data).expect("创建隔离 LOCALAPPDATA 失败");
    std::env::set_var("LOCALAPPDATA", &local_data);
    let webview = root.join("webview");
    std::fs::create_dir(&webview).expect("创建隔离 WebView2 目录失败");
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview);
    let code = match create_acceptance_runtime(&local_data, Some(std::process::id())) {
        Ok(runtime) => {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_app(runtime.clone(), mode)
            }));
            runtime.shutdown();
            result.unwrap_or(2)
        }
        Err(_) => 1,
    };
    if code == 2 {
        eprintln!("退出或自建窗口清理未确认，保留隔离数据与锁");
        return 1;
    }
    if std::fs::remove_dir_all(&root).is_err() || root.exists() {
        eprintln!("FAIL 隔离临时根清理失败");
        return 1;
    }
    if !lock.release() {
        eprintln!("未获得完整阶段及清理回执，请按说明核实测量锁");
        return 1;
    }
    if code == 0 {
        println!("PASS 已完成本次明确选择的场景，且已确认清理");
    }
    code
}

#[cfg(windows)]
fn run_app(runtime: ProductionRuntime, mode: receipt::Mode) -> i32 {
    runtime.start().expect("验收运行时应启动");
    let (etx, erx) = channel::<ObservationEvent>();
    let (otx, orx) = channel::<AutoFitAuditRecord>();
    runtime.set_auto_fit_audit_taps(
        Some(Arc::new(move |event| {
            let _ = etx.send(event.clone());
        })),
        Some(Arc::new(move |record| {
            let _ = otx.send(record.clone());
        })),
    );
    assert!(runtime.enable_auto_fit_dev(), "开发开关应经环境入口启用");
    let (result_tx, result_rx) = channel();
    let phase_runtime = runtime.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancelled.clone();
    let event_cancel = cancelled.clone();
    let ready = Arc::new(AtomicBool::new(false));
    let worker_ready = ready.clone();
    let app = tauri::Builder::default()
        .manage(runtime)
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
            ipc::commands::open_main_for_undo,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            phase_runtime.set_app_handle(handle.clone());
            std::thread::Builder::new().spawn(move || {
                finish_phases(
                    || run_phases(handle.clone(), phase_runtime, erx, orx, mode, worker_cancel),
                    |code| {
                        let _ = result_tx.send(code);
                        worker_ready.store(true, Ordering::Release);
                        handle.exit(code);
                    },
                );
            })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("验收 Tauri 应用应构建");
    let code = app.run_return(move |_, event| {
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
            // 用户退出即使比阶段结果迟到，也要撤销本轮通过资格。
            if receipt_pair::exit_requests_cancel(code, ready.load(Ordering::Acquire)) {
                event_cancel.store(true, Ordering::Release);
                api.prevent_exit();
            }
        }
    });
    receipt_pair::confirmed_exit(
        code,
        result_rx.recv_timeout(Duration::from_secs(10)).ok(),
        cancelled.load(Ordering::Acquire),
    )
}

#[cfg(windows)]
fn main() {
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag] if flag == "--start-single-card" => std::process::exit(run(receipt::Mode::Outside)),
        [flag] if flag == "--start-undo" => std::process::exit(run(receipt::Mode::Undo)),
        [flag] if flag == "--start-legacy" => std::process::exit(run(receipt::Mode::Legacy)),
        [flag] if flag == "--help" => {
            println!(
                "用法: auto_fit_toast_check --start-single-card | --start-undo | --start-legacy"
            );
        }
        _ => {
            eprintln!("需要另行取得开始授权，并明确指定单个 --start 场景");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn 夹具跳过非靶窗并只接受匹配身份() {
        let target = (42, 7);
        let (tx, rx) = channel();
        for event in [
            None,
            Some(((11, 7), 1)),
            Some(((42, 8), 2)),
            Some((target, 3)),
        ] {
            tx.send(event).unwrap();
        }
        drop(tx);
        assert_eq!(wait_matching(&rx, target, || {}, |event| event), Some(3));
        assert_eq!(wait_matching(&rx, target, || {}, |event| event), None);
    }
}
