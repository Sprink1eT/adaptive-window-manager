//! #170 Phase 2 隔离验收示例（执行者只编译不运行，主管真机运行）：
//! 驱动真实生产运行时与 Tauri 双窗（main + auto-fit-toast），仅操作本进程自建窗
//! 与隔离临时库，分三阶段机械核对：
//! A 不抢焦点：焦点基线窗保持前台时完成适配签提示，提示显隐全程不夺前台。
//! B 双窗隔离：提示窗可见且非前台；提示快照序列化零 windowId/reasonCode 泄露；
//!   绑定撤销只撤绑定组并恢复原位。
//! C 失败开主窗：销毁靶窗后绑定撤销转常驻失败提示，经最小意图打开并聚焦主窗，
//!   放弃后提示收尾 closed。
//!
//! 运行：先把鼠标点到按钮窗上并保持不动（阶段 A 等待前台基线 20 秒）。
//! 托盘/真实用户窗全程不碰；合成输入零注入（SetForegroundWindow 只设基线对照窗）。
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use std::path::PathBuf;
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
#[cfg(windows)]
use wm_core::frame_geometry::Rect;
#[cfg(windows)]
#[cfg(windows)]
use wm_win::window_actions::snapshot_for_identity;
#[cfg(windows)]
use wm_win::window_observation::ObservationEvent;
#[cfg(windows)]
use wm_win::window_snapshot::{WindowFrame, WindowIdentity};

#[cfg(windows)]
#[path = "auto_fit_toast_check/phases.rs"]
mod phases;
#[cfg(windows)]
#[path = "auto_fit_toast_check/ui.rs"]
mod ui;

#[cfg(windows)]
use ui::{foreground, is_visible, set_foreground, spawn_ui_thread, UiThread};

#[cfg(windows)]
struct PhaseResult {
    failures: Vec<String>,
    ui: UiThread,
    hwnds: Vec<usize>,
}

#[cfg(windows)]
struct Ctx {
    runtime: ProductionRuntime,
    ui: UiThread,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    failures: Vec<String>,
    hwnds: Vec<usize>,
}

#[cfg(windows)]
impl Ctx {
    fn check(&mut self, name: &str, cond: bool, detail: &str) {
        if cond {
            println!("PASS {name}：{detail}");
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
        self.hwnds.push(hwnd);
        hwnd
    }
    fn wait_new(&mut self) -> (u64, WindowIdentity, String) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "等待新窗观察事件超时");
            let event = self.events.recv_timeout(left).expect("观察通道异常");
            if let ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                ..
            } = event
            {
                return (
                    window.window_id.raw(),
                    identity,
                    app_key.expect("应有应用键").as_str().to_owned(),
                );
            }
        }
    }
    fn wait_adapted(&mut self, serial: u64) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "等待适配审计超时 serial={serial}");
            let record = self.outcomes.recv_timeout(left).expect("审计通道异常");
            if record.serial == serial && record.adapted {
                return;
            }
        }
    }
}

#[cfg(windows)]
const WS_VISIBLE: u32 = 0x1000_0000;
#[cfg(windows)]
const WS_OVERLAPPED: u32 = 0x00CF_0000;
#[cfg(windows)]
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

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
#[cfg(windows)]
fn run_phases(
    handle: tauri::AppHandle<tauri::Wry>,
    runtime: ProductionRuntime,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
) -> PhaseResult {
    let mut ctx = Ctx {
        runtime,
        ui: spawn_ui_thread(),
        events,
        outcomes,
        failures: Vec::new(),
        hwnds: Vec::new(),
    };
    let (baseline, monitor) = phases::baseline_and_seed(&mut ctx);
    phases::adapt_and_undo(&mut ctx, &handle, baseline, &monitor);
    phases::failure_open(&mut ctx, &handle);
    PhaseResult {
        failures: ctx.failures,
        ui: ctx.ui,
        hwnds: ctx.hwnds,
    }
}

#[cfg(windows)]
fn run() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("M3a 隔离验收：仅本进程自建窗 + 隔离临时库；先点击按钮窗保持前台。");
    let root: PathBuf = std::env::temp_dir().join(format!(
        "AdaptiveWM-auto-fit-toast-check-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("创建隔离根失败");
    let runtime =
        create_acceptance_runtime(&root, Some(std::process::id())).expect("验收运行时应创建");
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
    let (ready_tx, ready_rx) = channel::<tauri::AppHandle<tauri::Wry>>();
    let (result_tx, result_rx) = channel::<PhaseResult>();
    let phase_runtime = runtime.clone();
    std::thread::spawn(move || {
        let handle = ready_rx.recv().expect("主窗句柄应就绪");
        let result = run_phases(handle.clone(), phase_runtime, erx, orx);
        let code = if result.failures.is_empty() { 0 } else { 1 };
        let _ = result_tx.send(result);
        handle.exit(code);
    });
    let runtime_for_setup = runtime.clone();
    let setup_runtime = runtime_for_setup.clone();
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
            setup_runtime.set_app_handle(app.handle().clone());
            let _ = ready_tx.send(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("验收 Tauri 应用应构建");
    app.run_return(|_, _| {});
    let result = result_rx.recv_timeout(Duration::from_secs(10));
    let (failures, ui, hwnds) = match result {
        Ok(result) => (result.failures, Some(result.ui), result.hwnds),
        Err(_) => (
            vec!["示例阶段线程未在退出后回传结果".to_owned()],
            None,
            Vec::new(),
        ),
    };
    if let Some(ui) = &ui {
        for hwnd in &hwnds {
            ui.destroy(*hwnd);
        }
        ui.stop();
    }
    runtime_for_setup.shutdown();
    let cleaned = std::fs::remove_dir_all(&root).is_ok() && !root.exists();
    let mut failures = failures;
    if !cleaned {
        failures.push("cleanup:隔离临时根删除未成功".to_owned());
    }
    if failures.is_empty() {
        println!("M3a 隔离验收：全部通过");
        0
    } else {
        println!("M3a 隔离验收：失败 {} 项：{failures:?}", failures.len());
        1
    }
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--help") {
        println!("用法: auto_fit_toast_check（无参数；运行前置 ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV=1 由示例自设）");
        return;
    }
    std::process::exit(run());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}
