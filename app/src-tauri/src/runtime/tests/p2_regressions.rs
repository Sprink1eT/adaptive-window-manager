//! P2 审查修复回归测试：普通模式免热键线程、恢复末态防 TOCTOU、早退清理与并发防重入。

use std::sync::{Arc, Barrier, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::logging::UndoEventEmitter;
use super::super::production::create_production_runtime;
use super::*;
use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoPhase, UndoStateChangedEvent};

struct RacingFitEmitter {
    on_idle: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl UndoEventEmitter for RacingFitEmitter {
    fn emit_undo_state_changed(&self, event: &UndoStateChangedEvent) {
        if event.undo_state.phase == UndoPhase::Idle {
            if let Some(callback) = self.on_idle.lock().unwrap().take() {
                callback();
            }
        }
    }
}

#[test]
fn restore_loop_returns_confirmed_final_state_even_if_new_fit_begins_in_gap() {
    let store = Arc::new(FakeStore::new());
    let hotkeys = Arc::new(FakeHotkeyControl::new());
    let windows = Arc::new(FakeWindowBackend::new());
    let logger = Arc::new(MemoryLogger::default());
    let emitter = Arc::new(RacingFitEmitter {
        on_idle: Mutex::new(None),
    });
    let runtime = AppRuntime::new(
        LaunchMode::AcceptanceDemo,
        store,
        hotkeys,
        windows,
        logger,
        emitter.clone(),
    );
    runtime.start().unwrap();
    runtime.execute_demo_fit();

    // 在撤销确认进入 Idle 广播的瞬间立即插入新的待决组（模拟间隙新 Fit 入队）。
    let raced_token = Arc::new(Mutex::new(None));
    let raced_token_clone = raced_token.clone();
    let rt_for_hook = runtime.clone();
    *emitter.on_idle.lock().unwrap() = Some(Box::new(move || {
        let token = rt_for_hook.lock_undo().begin().expect("间隙应可开新待决组");
        *raced_token_clone.lock().unwrap() = Some(token);
    }));

    let result = runtime.execute_undo_last().unwrap();
    assert_eq!(
        result.phase,
        UndoPhase::Idle,
        "撤销必须返回末次 confirm_restore 的 Idle，不能受间隙新 Fit 污染误返 Pending"
    );
    assert_eq!(
        runtime.undo_state_ipc().unwrap().phase,
        UndoPhase::Pending,
        "确认间隙新待决组确实已生效"
    );
    let token = raced_token.lock().unwrap().take();
    if let Some(token) = token {
        let _ = runtime
            .lock_undo()
            .finish_fit(&token, &FakeIdentity(0), false);
    }
}

#[test]
fn concurrent_undo_reentry_rejected_with_busy() {
    let (runtime, _rig) = demo_runtime();
    runtime.execute_demo_fit();
    let barrier = Arc::new(Barrier::new(2));
    // 先由主线程锁进 Restoring 相位，另一线程并发重入 undo_last / retry_undo 必收 Busy。
    let _ = runtime.lock_undo().begin_undo().unwrap();
    let b1 = barrier.clone();
    let rt1 = runtime.clone();
    let handle = std::thread::spawn(move || {
        b1.wait();
        let e1 = rt1.execute_undo_last().unwrap_err();
        let e2 = rt1.execute_retry_undo().unwrap_err();
        (e1, e2)
    });
    barrier.wait();
    let (e1, e2) = handle.join().unwrap();
    assert_eq!(e1, IpcError::busy("undo_in_progress"));
    assert_eq!(e2, IpcError::busy("undo_in_progress"));
}

#[test]
fn start_failure_followed_by_shutdown_cleans_worker_and_store() {
    let (runtime, rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    runtime.start_demo_worker();
    rig.store.close();
    assert_eq!(runtime.start().unwrap_err(), IpcError::internal());
    runtime.shutdown();
    assert!(
        !runtime.request_demo_action("fit"),
        "启动失败后 shutdown 必须停止演示工作线程"
    );
}

#[test]
fn normal_mode_production_runtime_starts_without_win32_hotkey_thread() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("awm_p2_normal_{}_{}", std::process::id(), stamp));
    let runtime = create_production_runtime(LaunchMode::Normal, &dir).expect("普通模式应初始化");
    runtime.start().expect("普通模式启动不应注册热键");
    let bindings = runtime.list_hotkey_bindings_ipc().expect("应能读取保存表");
    assert_eq!(bindings.bindings.len(), 10);
    runtime.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
