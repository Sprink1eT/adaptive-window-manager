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
use std::sync::mpsc::{channel, Receiver};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;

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
use wm_win::window_snapshot::{read_window_snapshot, WindowFrame, WindowIdentity};

#[cfg(windows)]
#[path = "auto_fit_toast_check/phases.rs"]
mod phases;
#[cfg(windows)]
#[path = "auto_fit_toast_check/ui.rs"]
mod ui;

#[cfg(windows)]
use ui::{foreground, is_visible, set_foreground, spawn_ui_thread, UiThread};

#[cfg(windows)]
struct Ctx {
    runtime: ProductionRuntime,
    ui: UiThread,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    failures: Vec<String>,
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
        assert_ne!(hwnd, 0, "自建靶窗失败");
        hwnd
    }
    fn wait_new(&mut self, target: usize) -> (u64, WindowIdentity, String) {
        let expected = read_window_snapshot(HWND(target as *mut _))
            .expect("自建靶窗快照")
            .identity;
        // 同进程基线窗、WebView 和靶窗共用通道，按完整身份筛选后再读应用键。
        let (serial, app_key) = wait_matching(&self.events, expected, |event| match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                ..
            } => Some((identity, (window.window_id.raw(), app_key))),
            _ => None,
        })
        .expect("等待指定靶窗超时或观察通道断开");
        snapshot_for_identity(&expected).expect("观察到的靶窗身份已失效");
        (
            serial,
            expected,
            app_key.expect("应有应用键").as_str().to_owned(),
        )
    }

    fn wait_adapted(&mut self, serial: u64) {
        wait_matching(&self.outcomes, serial, |record| {
            record.adapted.then_some((record.serial, ()))
        })
        .expect("等待指定靶窗适配超时或审计通道断开");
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
fn wait_matching<E, K: Eq, V>(
    events: &Receiver<E>,
    expected: K,
    extract: impl Fn(E) -> Option<(K, V)>,
) -> Option<V> {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        // 忽略无关事件不能续期，包括通道一直有数据的情况。
        let left = deadline.checked_duration_since(std::time::Instant::now())?;
        let event = events.recv_timeout(left).ok()?;
        if let Some((key, value)) = extract(event) {
            if key == expected {
                return Some(value);
            }
        }
    }
}

#[cfg(windows)]
fn finish_phases(work: impl FnOnce() -> bool, exit: impl FnOnce(i32)) {
    // 观察超时或任意阶段断言失败时，先展开栈释放 UI，再通知主循环退出。
    let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(false);
    exit(i32::from(!passed));
}

#[cfg(windows)]
fn run_phases(
    handle: tauri::AppHandle<tauri::Wry>,
    runtime: ProductionRuntime,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
) -> bool {
    let mut ctx = Ctx {
        runtime,
        ui: spawn_ui_thread(),
        events,
        outcomes,
        failures: Vec::new(),
    };
    let (baseline, monitor) = phases::baseline_and_seed(&mut ctx);
    phases::adapt_and_undo(&mut ctx, &handle, baseline, &monitor);
    phases::failure_open(&mut ctx, &handle);
    ctx.ui.stop() && ctx.failures.is_empty()
}

#[cfg(windows)]
fn run() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("M3a 隔离验收：仅本进程自建窗 + 隔离临时库；先点击按钮窗保持前台。");
    let root = std::env::temp_dir().join(format!(
        "AdaptiveWM-auto-fit-toast-check-{}-{}",
        std::process::id(),
        adaptive_wm::runtime::logging::now_ms()
    ));
    // 只清理本次独占创建的目录，不删除同名历史数据。
    std::fs::create_dir(&root).expect("创建隔离根失败");
    let code = match create_acceptance_runtime(&root, Some(std::process::id())) {
        Ok(runtime) => {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_app(runtime.clone())));
            runtime.shutdown();
            result.unwrap_or(1)
        }
        Err(_) => 1,
    };
    if std::fs::remove_dir_all(&root).is_err() || root.exists() {
        eprintln!("FAIL 隔离临时根清理失败");
        return 1;
    }
    code
}

#[cfg(windows)]
fn run_app(runtime: ProductionRuntime) -> i32 {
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
            ipc::commands::report_toast_surface_height,
            ipc::commands::open_main_for_undo,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            phase_runtime.set_app_handle(handle.clone());
            std::thread::Builder::new().spawn(move || {
                finish_phases(
                    || run_phases(handle.clone(), phase_runtime, erx, orx),
                    |code| {
                        let _ = result_tx.send(code);
                        handle.exit(code);
                    },
                );
            })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("验收 Tauri 应用应构建");
    let code = app.run_return(|_, _| {});
    match result_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(0) if code == 0 => 0,
        _ => 1,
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
        assert_eq!(wait_matching(&rx, target, |event| event), Some(3));
        assert_eq!(wait_matching(&rx, target, |event| event), None);
    }
}
