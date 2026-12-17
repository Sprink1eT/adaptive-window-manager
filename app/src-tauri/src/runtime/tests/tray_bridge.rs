//! 托盘运行时联动场景（任务 84c）：暂停/恢复、验收模式撤销与刷新触发。
//! 全程走 Fake 热键与 Fake 窗口后端，断言只看呈现快照与不透明计数。

use std::sync::{Arc, Mutex};

use wm_core::hotkey::BindingTable;
use wm_core::tray::{
    build_tray_presentation, TrayIconKind, TrayLaunchMode, TrayMenuAction, TOOLTIP_ACTIVE,
    TOOLTIP_PAUSED,
};

use crate::ipc::types::{
    HotkeyAction as IpcActionAlias, HotkeyBinding, SetHotkeyBindingsRequest, UndoPhase,
};

use super::super::hotkeys::{HotkeyControl, HotkeyControlError, RebindOutcomeRt, StartupReportRt};
use super::super::tests::{
    build_runtime, demo_runtime, FakeHotkeyControl, FakeRuntime, FakeStore, FakeWindowBackend,
    MemoryLogger, RecordingEmitter, TestRig,
};
use super::super::tray_bridge::TrayRefreshSnapshot;
use super::super::{AppRuntime, LaunchMode};

/// 记录每次 `set_paused` 的热键替身：委托真实引擎，只多记一层调用。
struct RecordingHotkeyControl {
    inner: Arc<FakeHotkeyControl>,
    paused_calls: Arc<Mutex<Vec<bool>>>,
}

impl HotkeyControl for RecordingHotkeyControl {
    fn register_startup(
        &self,
        entries: &BindingTable,
    ) -> Result<StartupReportRt, HotkeyControlError> {
        self.inner.register_startup(entries)
    }
    fn active_registered(&self) -> Result<BindingTable, HotkeyControlError> {
        self.inner.active_registered()
    }
    fn rebind_atomic(&self, target: &BindingTable) -> Result<RebindOutcomeRt, HotkeyControlError> {
        self.inner.rebind_atomic(target)
    }
    fn restore_snapshot(
        &self,
        snapshot: &BindingTable,
    ) -> Result<RebindOutcomeRt, HotkeyControlError> {
        self.inner.restore_snapshot(snapshot)
    }
    fn set_paused(&self, paused: bool) -> Result<(), HotkeyControlError> {
        self.paused_calls.lock().unwrap().push(paused);
        self.inner.set_paused(paused)
    }
    fn shutdown(&self) {
        self.inner.shutdown();
    }
}

fn recording_demo_runtime() -> (FakeRuntime, TestRig, Arc<Mutex<Vec<bool>>>) {
    let store = Arc::new(FakeStore::new());
    let fake = Arc::new(FakeHotkeyControl::new());
    let paused_calls = Arc::new(Mutex::new(Vec::new()));
    let recorder: Arc<dyn HotkeyControl> = Arc::new(RecordingHotkeyControl {
        inner: fake.clone(),
        paused_calls: paused_calls.clone(),
    });
    let windows = Arc::new(FakeWindowBackend::new());
    let logger = Arc::new(MemoryLogger::default());
    let emitter = Arc::new(RecordingEmitter::default());
    let runtime = AppRuntime::new(
        LaunchMode::AcceptanceDemo,
        store.clone(),
        recorder,
        windows.clone(),
        logger.clone(),
        emitter.clone(),
    );
    runtime.start().expect("启动注册应成功");
    (
        runtime,
        TestRig {
            store,
            hotkeys: fake,
            windows,
            logger,
            emitter,
        },
        paused_calls,
    )
}

fn items_of(runtime: &FakeRuntime) -> Vec<(TrayMenuAction, &'static str, bool)> {
    build_tray_presentation(runtime.tray_inputs())
        .items
        .into_iter()
        .map(|item| (item.action, item.label, item.enabled))
        .collect()
}

fn refresh_probe(runtime: &FakeRuntime) -> Arc<Mutex<Vec<TrayRefreshSnapshot>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    runtime.set_tray_refresh_callback(Arc::new(move |snapshot| {
        recorded.lock().unwrap().push(snapshot);
    }));
    seen
}

fn binding(action: IpcActionAlias, chord: Option<&str>) -> HotkeyBinding {
    HotkeyBinding {
        action,
        chord: chord.map(str::to_owned),
    }
}

fn wait_until_idle(runtime: &FakeRuntime) {
    for _ in 0..400 {
        let done = runtime
            .undo_state_ipc()
            .map(|state| state.phase == UndoPhase::Idle && state.history_depth == 0)
            .unwrap_or(false);
        if done {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("等待托盘撤销完成超时");
}

#[test]
fn normal_mode_tray_only_quit_and_no_pause_or_undo() {
    let (runtime, _rig) = build_runtime(LaunchMode::Normal, true);
    // M1 场景：未授权普通启动（构建辅助默认给测试装配授权，此处显式撤销对齐）。
    runtime.set_auto_fit_authorized(false);
    assert!(!runtime.has_pauseable_feature());
    assert!(!runtime.toggle_pause());
    assert_eq!(runtime.tray_inputs().mode, TrayLaunchMode::Normal);
    // 即使直接造出可撤销记录，普通模式托盘也不得露面撤销/暂停。
    runtime.execute_demo_fit();
    assert!(runtime.undo_state_ipc().unwrap().can_undo);
    assert!(!runtime.request_tray_undo());
    let presentation = build_tray_presentation(runtime.tray_inputs());
    assert_eq!(presentation.tooltip, TOOLTIP_ACTIVE);
    assert_eq!(presentation.icon, TrayIconKind::Active);
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
}

#[test]
fn acceptance_pause_resume_full_path() {
    let (runtime, rig, paused_calls) = recording_demo_runtime();
    let refreshes = refresh_probe(&runtime);
    assert!(runtime.has_pauseable_feature());
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::TogglePause, "暂停", true),
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
    assert!(runtime.toggle_pause());
    assert_eq!(
        *paused_calls.lock().unwrap(),
        [true],
        "Fake 热键必须收到 set_paused(true)"
    );
    let paused_presentation = build_tray_presentation(runtime.tray_inputs());
    assert_eq!(paused_presentation.tooltip, TOOLTIP_PAUSED);
    assert_eq!(TOOLTIP_PAUSED, "自适应窗口管理器（已暂停）");
    assert_eq!(paused_presentation.icon, TrayIconKind::Paused);
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::TogglePause, "恢复", true),
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
    assert!(rig.logger.contains("tray pause toggled paused=true"));
    assert!(
        refreshes
            .lock()
            .unwrap()
            .iter()
            .any(|input| input.inputs.paused),
        "暂停后必须触发托盘刷新"
    );
    assert!(runtime.toggle_pause());
    assert_eq!(*paused_calls.lock().unwrap(), [true, false]);
    let resumed = build_tray_presentation(runtime.tray_inputs());
    assert_eq!(resumed.tooltip, TOOLTIP_ACTIVE);
    assert_eq!(resumed.icon, TrayIconKind::Active);
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::TogglePause, "暂停", true),
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
}

#[test]
fn zero_active_hotkeys_no_pause_and_no_state_tear() {
    let (runtime, rig, paused_calls) = recording_demo_runtime();
    let refreshes = refresh_probe(&runtime);
    runtime
        .set_hotkey_bindings_ipc(&SetHotkeyBindingsRequest {
            bindings: vec![
                binding(IpcActionAlias::Fit, None),
                binding(IpcActionAlias::Undo, None),
            ],
        })
        .unwrap();
    let refresh_count_after_rebind = refreshes.lock().unwrap().len();
    assert!(refresh_count_after_rebind > 0, "重绑必须触发刷新");
    assert!(!runtime.has_pauseable_feature());
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
    assert!(!runtime.toggle_pause(), "无可暂停功能必须安全无操作");
    assert!(!runtime.tray_inputs().paused, "无操作不得撕裂暂停标志");
    assert!(
        paused_calls.lock().unwrap().is_empty(),
        "无可暂停功能不得调用后端 set_paused"
    );
    assert!(!rig.logger.contains("tray pause toggled"));
    assert_eq!(
        refreshes.lock().unwrap().len(),
        refresh_count_after_rebind,
        "无操作不得触发刷新"
    );
}

#[test]
fn acceptance_fit_then_tray_undo_removes_menu_item() {
    let (runtime, rig) = demo_runtime();
    runtime.start_demo_worker();
    let refreshes = refresh_probe(&runtime);
    runtime.execute_demo_fit();
    assert!(runtime.undo_state_ipc().unwrap().can_undo);
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::UndoLast, "撤销上一步", true),
            (TrayMenuAction::TogglePause, "暂停", true),
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
    assert!(
        !refreshes.lock().unwrap().is_empty(),
        "撤销相位变化必须触发托盘刷新"
    );
    assert!(runtime.request_tray_undo(), "必须投递到演示工作线程");
    wait_until_idle(&runtime);
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::TogglePause, "暂停", true),
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ],
        "撤销完成后撤销项必须消失"
    );
    assert_eq!(rig.windows.state.lock().unwrap().restore_calls, [7]);
    assert!(!runtime.request_tray_undo(), "无记录不得再投递");
}

#[test]
fn hotkey_changes_trigger_tray_refresh() {
    let (runtime, _rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    let refreshes = refresh_probe(&runtime);
    runtime.start().unwrap();
    assert!(
        refreshes
            .lock()
            .unwrap()
            .iter()
            .any(|input| input.inputs.has_pauseable_feature),
        "启动注册完成后必须刷新且快照含暂停功能"
    );
    let before = refreshes.lock().unwrap().len();
    runtime
        .set_hotkey_bindings_ipc(&SetHotkeyBindingsRequest {
            bindings: vec![
                binding(IpcActionAlias::Fit, Some("Ctrl+Alt+G")),
                binding(IpcActionAlias::Undo, Some("Ctrl+Alt+H")),
            ],
        })
        .unwrap();
    assert!(refreshes.lock().unwrap().len() > before, "重绑必须触发刷新");
    assert!(
        refreshes
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .inputs
            .has_pauseable_feature
    );
    runtime
        .set_hotkey_bindings_ipc(&SetHotkeyBindingsRequest {
            bindings: vec![
                binding(IpcActionAlias::Fit, None),
                binding(IpcActionAlias::Undo, None),
            ],
        })
        .unwrap();
    assert!(
        !refreshes
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .inputs
            .has_pauseable_feature,
        "清空活跃热键后刷新快照必须收起暂停功能"
    );
    assert_eq!(
        items_of(&runtime),
        [
            (TrayMenuAction::OpenMain, "打开适窗", true),
            (TrayMenuAction::Quit, "退出", true),
        ]
    );
}

#[test]
fn old_worker_refresh_arriving_after_pause_does_not_revert_menu() {
    let (runtime, _rig) = build_runtime(LaunchMode::Normal, false);
    let (tx, rx) = std::sync::mpsc::channel();
    let timeout = std::time::Duration::from_secs(2);
    runtime.set_deferred_tray_refresh(move |read| tx.send(read).unwrap());
    let worker = runtime.clone();
    assert!(
        std::thread::spawn(move || worker.set_auto_fit_dev_enabled(true))
            .join()
            .unwrap()
    );
    let old = rx.recv_timeout(timeout).unwrap();
    let initial = old().unwrap();
    assert_eq!(initial.auto_fit_checked, Some(true));
    assert!(!initial.inputs.paused);
    // 后台刚生成的开关刷新最后才到达。先在主线程处理暂停，再执行旧回调。
    assert!(runtime.toggle_pause());
    let pause = rx.recv_timeout(timeout).unwrap();
    let current = pause().unwrap();
    assert!(current.inputs.paused);
    assert_eq!(old(), Some(current), "迟到刷新不可把已暂停重新画成活跃");
    runtime.shutdown();
    assert!(old().is_none(), "退出后不得重建菜单");
    let weak = Arc::downgrade(&runtime.inner);
    drop(runtime);
    assert!(weak.upgrade().is_none(), "刷新回调不得持有运行时强引用");
}

#[test]
fn deferred_demo_refresh_reads_latest_state_without_waiting_for_hotkey_pump() {
    let (runtime, rig) = demo_runtime();
    let (tx, rx) = std::sync::mpsc::channel();
    let timeout = std::time::Duration::from_secs(2);
    runtime.set_deferred_tray_refresh(move |read| tx.send(read).unwrap());
    let worker = runtime.clone();
    std::thread::spawn(move || worker.execute_demo_fit())
        .join()
        .unwrap();
    let old = rx.recv_timeout(timeout).unwrap();

    // 通知已排进 UI 队列，热键消息泵此时正忙。放行前必须读完，失败也先释放替身再回收线程。
    let observed = std::thread::scope(|scope| {
        let (send, recv) = std::sync::mpsc::channel();
        rig.hotkeys.while_busy(|| {
            let read = old.clone();
            scope.spawn(move || send.send(read()).ok());
            recv.recv_timeout(timeout)
        })
    });
    let initial = observed.expect("UI 刷新不能同步等热键消息泵").unwrap();
    assert!(initial.inputs.has_pauseable_feature);
    assert!(initial.inputs.can_undo);

    // 迟到的同一条刷新不能覆盖更新的撤销、暂停或已清空的注册集。
    runtime.execute_undo_last().unwrap();
    assert!(runtime.toggle_pause());
    let paused = old().unwrap();
    assert!(paused.inputs.paused);
    assert!(!paused.inputs.can_undo);
    let clear = SetHotkeyBindingsRequest {
        bindings: vec![
            binding(IpcActionAlias::Fit, None),
            binding(IpcActionAlias::Undo, None),
        ],
    };
    rig.store
        .fail_bindings
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(runtime.set_hotkey_bindings_ipc(&clear).is_err());
    assert!(
        old().unwrap().inputs.has_pauseable_feature,
        "落盘失败已回滚"
    );
    rig.store
        .fail_bindings
        .store(false, std::sync::atomic::Ordering::SeqCst);
    runtime.set_hotkey_bindings_ipc(&clear).unwrap();
    assert!(!old().unwrap().inputs.has_pauseable_feature);
    runtime.shutdown();
    assert!(old().is_none());
}

#[test]
fn deferred_demo_refresh_tracks_registration_skips_rebind_and_backend_failure() {
    let (runtime, rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    let (tx, rx) = std::sync::mpsc::channel();
    runtime.set_deferred_tray_refresh(move |read| tx.send(read).unwrap());
    rig.hotkeys.fail_vk(super::vk_of("F"));
    rig.hotkeys.fail_vk(super::vk_of("Z"));
    runtime.start().unwrap();
    let old = rx.try_recv().unwrap();
    assert!(!old().unwrap().inputs.has_pauseable_feature);

    let bind = SetHotkeyBindingsRequest {
        bindings: vec![binding(IpcActionAlias::Fit, Some("Ctrl+Alt+G"))],
    };
    runtime.set_hotkey_bindings_ipc(&bind).unwrap();
    assert!(old().unwrap().inputs.has_pauseable_feature);
    rig.hotkeys.shutdown();
    assert!(runtime.set_hotkey_bindings_ipc(&bind).is_err());
    assert!(!old().unwrap().inputs.has_pauseable_feature);
    assert!(!runtime.toggle_pause());
    runtime.shutdown();
    assert!(old().is_none());
}
