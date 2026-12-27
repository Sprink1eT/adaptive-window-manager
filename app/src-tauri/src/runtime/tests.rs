//! 运行时单测 harness：Fake 热键（83a 真实引擎）、Fake 窗口与内存存储。
//!
//! 场景分两文件：`hotkey_cases`（模式/热键表/设置）与 `demo`（fit/undo
//! 演示动作）；本文件只放替身与装配辅助，全部脱离真实 Win32 窗口操作。

mod auto_fit;
mod auto_fit_legacy_key;
mod auto_fit_lifecycle;
mod auto_fit_probe;
mod auto_fit_toast;
mod auto_fit_toast_service;
mod demo;
mod event_delivery;
mod first_placement;
mod first_placement_regressions;
mod hotkey_cases;
mod hotkey_fake;
mod hotkey_rebind;
mod p2_regressions;
mod tray_bridge;
mod window_fake;
mod write_origin;

pub(crate) use hotkey_fake::FakeHotkeyControl;
pub(crate) use window_fake::{FakeIdentity, FakeSnapshot, FakeWindowBackend, RestoreGate};

use std::sync::{Arc, Mutex};

use wm_core::frame_geometry::Rect;
use wm_core::hotkey::HotkeyCombo;
use wm_store::{AppSettings, SettingsStore, StoreError, StoredHotkeyTable};

use super::logging::{RuntimeLogger, UndoEventEmitter};
use super::{AppRuntime, LaunchMode, StorePort};
use crate::ipc::types::{UndoPhase, UndoStateChangedEvent};

/// 记录全部日志行的内存日志器（脱敏断言的对象）。
#[derive(Default)]
pub(crate) struct MemoryLogger {
    pub lines: Mutex<Vec<String>>,
}

impl RuntimeLogger for MemoryLogger {
    fn log(&self, message: &str) {
        self.lines.lock().unwrap().push(message.to_owned());
    }
}

impl MemoryLogger {
    pub fn joined(&self) -> String {
        self.lines.lock().unwrap().join("\n")
    }
    pub fn contains(&self, needle: &str) -> bool {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains(needle))
    }
}

/// 记录全部已发射撤销事件的内存发射器。
#[derive(Default)]
pub(crate) struct RecordingEmitter {
    pub events: Mutex<Vec<UndoStateChangedEvent>>,
}

impl UndoEventEmitter for RecordingEmitter {
    fn emit_undo_state_changed(&self, event: &UndoStateChangedEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

impl RecordingEmitter {
    pub fn phases(&self) -> Vec<UndoPhase> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.undo_state.phase)
            .collect()
    }
}

/// 可注入落盘失败的内存存储（委托真实 `open_in_memory` 的完整逻辑）。
pub(crate) struct FakeStore {
    pub inner: Mutex<Option<SettingsStore>>,
    pub fail_settings: std::sync::atomic::AtomicBool,
    pub fail_bindings: std::sync::atomic::AtomicBool,
    pub fail_local_only: std::sync::atomic::AtomicBool,
    pub manual_puts: std::sync::atomic::AtomicUsize,
    pub closed: std::sync::atomic::AtomicBool,
    /// 可控交错：首次读取指定键时通知 `entered` 并停到 `release` 收到信号。
    pub get_gate: Mutex<Option<StoreGate>>,
    /// 同上，停在首次写入指定键处（模拟 SQLite 忙等或磁盘阻塞）。
    pub put_gate: Mutex<Option<StoreGate>>,
}

/// `FakeStore` 读写路径上的一次性停靠点。
pub(crate) struct StoreGate {
    pub app_key: String,
    pub entered: std::sync::mpsc::Sender<()>,
    pub release: std::sync::mpsc::Receiver<()>,
}

impl StoreGate {
    /// 命中指定键时取出停靠点，通知已进入并阻塞到放行。
    fn pass(slot: &Mutex<Option<StoreGate>>, app_key: &str) {
        let gate = {
            let mut slot = slot.lock().unwrap();
            if slot.as_ref().is_some_and(|gate| gate.app_key == app_key) {
                slot.take()
            } else {
                None
            }
        };
        if let Some(gate) = gate {
            let _ = gate.entered.send(());
            let _ = gate.release.recv();
        }
    }
}

impl FakeStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Some(SettingsStore::open_in_memory().expect("内存库应打开"))),
            fail_settings: std::sync::atomic::AtomicBool::new(false),
            fail_bindings: std::sync::atomic::AtomicBool::new(false),
            fail_local_only: std::sync::atomic::AtomicBool::new(false),
            manual_puts: std::sync::atomic::AtomicUsize::new(0),
            closed: std::sync::atomic::AtomicBool::new(false),
            get_gate: Mutex::new(None),
            put_gate: Mutex::new(None),
        }
    }
    fn err() -> StoreError {
        StoreError::CorruptData {
            field: "fake_store_failure",
        }
    }
}

impl StorePort for FakeStore {
    fn get_settings(&self) -> Result<AppSettings, StoreError> {
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(Self::err)?
            .get_settings()
    }
    fn set_settings(&self, settings: AppSettings) -> Result<AppSettings, StoreError> {
        if self.fail_settings.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Self::err());
        }
        self.inner
            .lock()
            .unwrap()
            .as_mut()
            .ok_or_else(Self::err)?
            .set_settings(settings)
    }
    fn get_hotkey_bindings(&self) -> Result<StoredHotkeyTable, StoreError> {
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(Self::err)?
            .get_hotkey_bindings()
    }
    fn set_hotkey_bindings(
        &self,
        table: &StoredHotkeyTable,
    ) -> Result<StoredHotkeyTable, StoreError> {
        StoreGate::pass(&self.put_gate, "hotkeys");
        if self.fail_bindings.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Self::err());
        }
        self.inner
            .lock()
            .unwrap()
            .as_mut()
            .ok_or_else(Self::err)?
            .set_hotkey_bindings(table)
    }
    fn get_local_only_apps(&self) -> Result<Vec<String>, StoreError> {
        if self
            .fail_local_only
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Self::err());
        }
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(Self::err)?
            .get_local_only_apps()
    }

    fn get_manual_geometry(&self, app_key: &str) -> Option<wm_store::ManualGeometry> {
        StoreGate::pass(&self.get_gate, app_key);
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|store| store.get_manual_geometry(app_key))
    }

    fn put_manual_geometry(
        &self,
        record: &wm_store::ManualGeometry,
    ) -> Result<wm_store::ManualGeometry, StoreError> {
        StoreGate::pass(&self.put_gate, &record.app_key);
        self.manual_puts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner
            .lock()
            .unwrap()
            .as_mut()
            .ok_or_else(Self::err)?
            .put_manual_geometry(record)
    }

    fn list_manual_geometry(&self) -> Vec<wm_store::ManualGeometry> {
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .map(|store| store.list_manual_geometry())
            .unwrap_or_default()
    }
    fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut slot) = self.inner.lock() {
            *slot = None;
        }
    }
}

/// 测试装配的运行时类型别名。
pub(crate) type FakeRuntime = AppRuntime<FakeWindowBackend, FakeStore>;

/// 一组共享替身句柄，便于各场景布防与断言。
pub(crate) struct TestRig {
    pub store: Arc<FakeStore>,
    pub hotkeys: Arc<FakeHotkeyControl>,
    pub windows: Arc<FakeWindowBackend>,
    pub logger: Arc<MemoryLogger>,
    pub emitter: Arc<RecordingEmitter>,
}

/// 装配运行时；`start=true` 时立即执行启动注册（多数场景需要）。
pub(crate) fn build_runtime(mode: LaunchMode, start: bool) -> (FakeRuntime, TestRig) {
    let store = Arc::new(FakeStore::new());
    let hotkeys = Arc::new(FakeHotkeyControl::new());
    let windows = Arc::new(FakeWindowBackend::new());
    let logger = Arc::new(MemoryLogger::default());
    let emitter = Arc::new(RecordingEmitter::default());
    let runtime = AppRuntime::new(
        mode,
        store.clone(),
        hotkeys.clone(),
        windows.clone(),
        logger.clone(),
        emitter.clone(),
    );
    // 测试装配默认授权普通模式运行时（自动适配单测据此启用开关）；
    // M1 未授权场景由用例显式 set_auto_fit_authorized(false) 对齐。
    if mode == LaunchMode::Normal {
        runtime.set_auto_fit_authorized(true);
    }
    assert!(runtime
        .inner
        .auto_fit
        .install
        .set(Box::new(|_| true))
        .is_ok());
    if start {
        runtime.start().expect("启动注册应成功");
    }
    (
        runtime,
        TestRig {
            store,
            hotkeys,
            windows,
            logger,
            emitter,
        },
    )
}

/// 常用快捷：验收模式且已启动。
pub(crate) fn demo_runtime() -> (FakeRuntime, TestRig) {
    build_runtime(LaunchMode::AcceptanceDemo, true)
}

pub(crate) fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// 默认演示目标矩形（与 Fake 工作区 1920x1040 对应的居中 75%）。
pub(crate) fn expected_target() -> Rect {
    wm_core::window_write::demo_fit_target_rect(rect(0, 0, 1920, 1040)).unwrap()
}

/// 由单字键名取 vk（如 "G" → Ctrl+Alt+G 的主键码），供 1409 布防。
pub(crate) fn vk_of(letter: &str) -> u32 {
    u32::from(
        HotkeyCombo::parse_persistent(&format!("Ctrl+Alt+{letter}"))
            .expect("测试键应可解析")
            .vk(),
    )
}
