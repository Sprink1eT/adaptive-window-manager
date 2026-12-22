//! 新窗自动适配协调器（#168 / ADR 0007/0008）：开发开关默认关闭、
//! 发现期登记、写前复核、显示器换算、不还原写入与真实撤销的接线层。
//!
//! 子模块：`discover`（发现期登记）、`prewrite`（写前复核与写入）、
//! `manual`（手动几何记录）。不变量：开关关闭时绝不写窗/不入撤销栈；
//! 显式启用只处理其后新窗；暂停只叠加关闭、绝不绕过开发开关。

pub(super) mod discover;
pub(super) mod legacy_key;
pub(super) mod manual;
pub(super) mod prewrite;

use std::sync::{Arc, Mutex};

use wm_core::auto_fit_policy::{AppId, AutoFitPolicy};
use wm_core::monitor_geometry::{convert_stored_geometry, CurrentMonitor, StoredGeometry};
use wm_store::{ManualGeometry, StoreError};

use crate::ipc::error::IpcError;
use crate::ipc::types::UndoState;

use super::demo_actions::{MonitorRt, WindowBackend};
use super::{store_error_kind, AppRuntime, LaunchMode, StorePort};

/// 候选宽限（毫秒）：发现与写前复核须在此时窗内完成，正常路径为毫秒级。
pub(super) const GRACE_PERIOD_MS: u64 = 30_000;
/// `SW_SHOWNORMAL`：写前快照必须普通态，否则直接跳过（禁 `SW_RESTORE`）。
pub(super) const SHOW_CMD_NORMAL: u32 = 1;

/// 开发开关环境变量名：本机显式置 `1` 时本次启动启用，绝不落盘。
const DEV_ENV_KEY: &str = "ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV";

/// 本次启动是否显式启用开发开关（`main` 与验收示例共用同一入口）。
pub fn auto_fit_dev_env_enabled() -> bool {
    std::env::var(DEV_ENV_KEY).as_deref() == Ok("1")
}

/// M3a 授权判定入口再导出（实现收口在 auto_fit_toast_ipc，便于本文件瘦身）。
pub use super::auto_fit_toast_ipc::auto_fit_dev_authorized;

/// 结果审计旁路类型（验收装配用；生产路径不设置）。
pub(crate) type OutcomeTap = Arc<dyn Fn(&AutoFitAuditRecord) + Send + Sync>;
/// 观察事件旁路类型（验收装配用；生产路径不设置）。
#[cfg(windows)]
pub(crate) type ObservationTap =
    Arc<dyn Fn(&wm_win::window_observation::ObservationEvent) + Send + Sync>;

/// 一次适配判定的审计记录（只读旁路：供验收统计，绝不参与判定）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoFitAuditRecord {
    pub serial: u64,
    pub elapsed_ms: u64,
    pub outcome_kind: String,
    pub reason_code: String,
    /// 仅真实写入成功（回读达标且确有改动）为真。
    pub changed: bool,
    /// 命中成功：仅 `Succeeded{changed:true}` 为真（P2-1）。
    pub adapted: bool,
}

/// 开发开关状态：与托盘暂停、正式用户偏好严格分离，重启回默认关闭。
#[derive(Clone, Copy)]
pub(super) struct DevSwitch {
    pub(super) enabled: bool,
    pub(super) generation: u64,
}

/// 观察运行时共享槽：生产装配时由 `Win32WindowBackend` 与协调器共用同一槽，
/// 使恢复/写入路径能经后端钩子登记自写保护（#168 返修）。
#[cfg(windows)]
pub(crate) type ObservationSlot = Arc<Mutex<Option<Box<dyn AutoFitObservationHandle>>>>;

/// 自动适配共享状态：开关、策略、验收装配参数与（Windows）观察/工作线程槽位。
pub struct AutoFitState {
    pub(super) switch: Mutex<DevSwitch>,
    pub(super) policy: Mutex<AutoFitPolicy>,
    /// 验收装配的被观察进程（`None`=全部进程，生产默认）。
    pub(super) watched_pid: Mutex<Option<u32>>,
    /// 验收等待期冲突注入延迟（毫秒，默认 0；仅验收入口可设）。
    pub(super) prewrite_delay_ms: Mutex<u64>,
    /// 只读审计旁路（判定结果统计；未设置时零开销短路）。
    #[cfg(windows)]
    pub(super) placement_preference: Mutex<Option<wm_win::window_observation::VerifiedPreference>>,
    pub(super) outcome_tap: Mutex<Option<OutcomeTap>>,
    /// 仅普通交互启动在托盘就绪后允许提交首次选择，开发和验收会话不写用户开关。
    pub(super) user_session: std::sync::OnceLock<()>,
    /// 已明确选择的用户可以从托盘切换，实际是否观察仍由 switch 决定。
    pub(super) authorized: Mutex<bool>,
    /// M3a 提示与开关会话服务（sessionId/stateVersion/toastSeq 与墓碑同锁）。
    pub(super) toast: Mutex<super::auto_fit_toast::AutoFitToastService>,
    #[cfg(windows)]
    pub(super) observation: ObservationSlot,
    /// 暂停只串行化热键切换与标志更新，不等观察器或写窗。
    pub(super) pause_transition: Mutex<()>,
    /// 安装、分发与写入收尾相互串行；退出只在后台获取。
    pub(super) lifecycle: Mutex<()>,
    /// 迁移/水位串行锁（#232）：「新窗资格检查 + 旧键迁移落库」与暂停/恢复的
    /// 标志和水位推进互斥。持有者可做存储与日志 I/O，所以主线程绝不获取它：
    /// 只有观察线程与托盘切换后台线程会等它。
    /// 全仓锁序：lifecycle → resume_admission → tray_state；
    /// pause_transition → resume_admission → tray_state。持有它时不得再取
    /// lifecycle、pause_transition、策略或撤销锁，也不得等窗口后端或其他线程。
    pub(super) resume_admission: Mutex<()>,
    /// 测试探针：暂停切换到达串行锁时报告是否须等待（true = 已被占用）。
    #[cfg(test)]
    pub(crate) admission_probe: Mutex<Option<std::sync::mpsc::Sender<bool>>>,
    pub(super) install: std::sync::OnceLock<Box<dyn Fn(u64) -> bool + Send + Sync>>,
    #[cfg(windows)]
    pub(super) observation_tap: Mutex<Option<ObservationTap>>,
    #[cfg(windows)]
    pub(super) worker_tx:
        Mutex<Option<Arc<std::sync::mpsc::Sender<super::auto_fit_observe::SourcedObservation>>>>,
    #[cfg(windows)]
    pub(super) worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Default for AutoFitState {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoFitState {
    pub fn new() -> Self {
        Self {
            switch: Mutex::new(DevSwitch {
                enabled: false,
                generation: 0,
            }),
            policy: Mutex::new(AutoFitPolicy::new(GRACE_PERIOD_MS).expect("宽限非零必可构造")),
            watched_pid: Mutex::new(None),
            prewrite_delay_ms: Mutex::new(0),
            #[cfg(windows)]
            placement_preference: Mutex::new(None),
            outcome_tap: Mutex::new(None),
            user_session: std::sync::OnceLock::new(),
            authorized: Mutex::new(false),
            toast: Mutex::new(super::auto_fit_toast::AutoFitToastService::new(
                super::auto_fit_toast_ipc::next_auto_fit_session_id(),
                super::logging::now_ms(),
            )),
            #[cfg(windows)]
            observation: Arc::new(Mutex::new(None)),
            pause_transition: Mutex::new(()),
            lifecycle: Mutex::new(()),
            resume_admission: Mutex::new(()),
            #[cfg(test)]
            admission_probe: Mutex::new(None),
            install: std::sync::OnceLock::new(),
            #[cfg(windows)]
            observation_tap: Mutex::new(None),
            #[cfg(windows)]
            worker_tx: Mutex::new(None),
            #[cfg(windows)]
            worker: Mutex::new(None),
        }
    }

    /// 以共享观察槽构造（生产装配与后端共用同一槽，见 `ObservationSlot`）。
    #[cfg(windows)]
    pub(crate) fn with_observation_slot(slot: Option<ObservationSlot>) -> Self {
        let mut state = Self::new();
        if let Some(slot) = slot {
            state.observation = slot;
        }
        state
    }
}

/// 观察运行时句柄抽象（生产实现包 `WindowObservationRuntime`）。
#[cfg(windows)]
pub(crate) trait AutoFitObservationHandle: Send {
    fn shutdown(&mut self) -> Result<(), String>;
    fn start_preferences(
        &self,
        _window: wm_win::window_observation::ObservedWindow,
        _tolerance: wm_core::manual_preference::PreferenceTolerance,
    ) -> Option<wm_win::window_observation::ManualPreferenceSession> {
        None
    }
    fn wait_state(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> wm_core::auto_fit_policy::WaitInteractionState;
    fn mark_if_idle(
        &self,
        _window: &wm_win::window_observation::ObservedWindow,
    ) -> Option<wm_win::window_observation::PendingFitWriteMark> {
        None
    }
    /// 按已核实身份登记自写保护（写入/恢复路径不持有观察序列号时用）。
    fn mark_programmatic_identity(
        &self,
        identity: &wm_win::window_snapshot::WindowIdentity,
    ) -> bool;
}

/// 记录指纹：发现期与写前各读一次存储记录比对，变化即放弃旧候选。
pub(super) type ManualFingerprint = (i32, i32, i32, i32, i32, String);

pub(super) fn fingerprint(record: &ManualGeometry) -> ManualFingerprint {
    (
        record.offset_x,
        record.offset_y,
        record.width,
        record.height,
        record.dpi,
        record.monitor_key.clone(),
    )
}

/// 把存储记录换算到当前显示器；无记录返回无缓存码。
pub(super) fn convert_record(
    record: Option<&ManualGeometry>,
    monitors: &[MonitorRt],
) -> Result<wm_core::frame_geometry::Rect, &'static str> {
    let Some(record) = record else {
        return Err("no_cached_geometry");
    };
    let current: Vec<CurrentMonitor> = monitors
        .iter()
        .map(|m| CurrentMonitor {
            monitor_key: m.monitor_key.clone(),
            work_area: m.work_area,
            dpi: m.dpi,
        })
        .collect();
    convert_stored_geometry(
        StoredGeometry {
            offset_x: record.offset_x,
            offset_y: record.offset_y,
            width: record.width,
            height: record.height,
            record_dpi: record.dpi,
        },
        &record.monitor_key,
        &current,
    )
    .map_err(|skip| skip.code())
}

/// 由不透明应用键文本取数值 `AppId`（与 `wm-win` 的 `AppKey::app_id` 同口径）。
pub(super) fn app_id_from_key_text(key: &str) -> Option<AppId> {
    let raw = u64::from_str_radix(key.get(4..20)?, 16).ok()?;
    Some(AppId::new(raw).unwrap_or_else(|| AppId::new(1).expect("1 必为有效 AppId")))
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 暂停只限制新窗资格，合法手调仍须流向记录器。
    pub(super) fn begin_observation(
        &self,
        generation: u64,
    ) -> Option<std::sync::MutexGuard<'_, ()>> {
        let dispatch = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let switch = *self
            .inner
            .auto_fit
            .switch
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        (switch.enabled
            && switch.generation == generation
            && self.auto_fit_authorized()
            && !self.shutting_down())
        .then_some(dispatch)
    }

    /// 当前开关快照：返回 (有效启用, 代次)；有效 = 已授权且开发开且未暂停。
    pub(super) fn auto_fit_switch(&self) -> (bool, u64) {
        let (enabled, generation) = {
            let guard = match self.inner.auto_fit.switch.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            (guard.enabled, guard.generation)
        };
        (
            enabled
                && self.auto_fit_authorized()
                && !self.auto_fit_paused()
                && !self.shutting_down(),
            generation,
        )
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 撤销授权时同步关闭开关并退订，托盘无授权入口。
    pub fn set_auto_fit_authorized(&self, authorized: bool) {
        let guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *self
            .inner
            .auto_fit
            .authorized
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = authorized;
        if !authorized {
            self.change_auto_fit_locked(false);
        }
        drop(guard);
        self.sync_auto_fit_switch_state();
    }

    /// 显式切换开发开关（默认关闭；验收演示模式与未授权一律拒绝启用）。
    /// 每次真实切换递增代次；启用时以存储快照种子策略缓存；
    /// 真实变化同步到 M3a 快照服务（stateVersion +1 并定向通知 main）。
    pub fn set_auto_fit_dev_enabled(&self, enabled: bool) -> bool {
        let guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let result = self.change_auto_fit_locked(enabled);
        drop(guard);
        self.sync_auto_fit_switch_state();
        result
    }
    pub(super) fn change_auto_fit_locked(&self, enabled: bool) -> bool {
        if enabled
            && (!self.auto_fit_authorized()
                || self.inner.mode == LaunchMode::AcceptanceDemo
                || self.shutting_down())
        {
            return false;
        }
        let state = &self.inner.auto_fit;
        let generation = {
            let mut switch = state.switch.lock().unwrap_or_else(|e| e.into_inner());
            if switch.enabled == enabled {
                return true;
            }
            switch.enabled = false;
            switch.generation += 1;
            switch.generation
        };
        *self
            .inner
            .write_cutoffs
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = manual::WriteCutoffs::new();
        #[cfg(windows)]
        self.inner
            .groups
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        #[cfg(windows)]
        if !self.retire_observer() {
            return false;
        }
        if enabled {
            if !state
                .install
                .get()
                .is_some_and(|install| install(generation))
            {
                return false;
            }
            self.seed_auto_fit_policy_from_store();
        }
        state
            .switch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .enabled = enabled;
        self.inner.logger.log(&format!(
            "auto_fit dev switch enabled={enabled} generation={generation}"
        ));
        true
    }
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 隐私名单读取（Fail-Closed，#168 返修 P1-1）：失败返回 `None`，
    /// 调用方必须据此拒绝启用/跳过写入，绝不以空名单继续。
    pub(super) fn auto_fit_local_only(&self) -> Option<Vec<String>> {
        match self.inner.store.get_local_only_apps() {
            Ok(apps) => Some(apps),
            Err(error) => {
                self.inner.logger.log(&format!(
                    "auto_fit privacy read failed error={}",
                    store_error_kind(&error)
                ));
                None
            }
        }
    }

    /// 发射一条审计记录（旁路只读；未设置旁路时零开销短路）。
    pub(super) fn emit_auto_fit_audit(&self, record: AutoFitAuditRecord) {
        let tap = match self.inner.auto_fit.outcome_tap.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if let Some(tap) = tap {
            tap(&record);
        }
    }

    /// 跳过类审计记录（未命中：绝不计入成功耗时，P2-1）。
    pub(super) fn audit_skip(&self, serial: u64, appeared_at_ms: u64, reason: &str) {
        self.emit_auto_fit_audit(AutoFitAuditRecord {
            serial,
            elapsed_ms: self.inner.windows.tick_ms().saturating_sub(appeared_at_ms),
            outcome_kind: "skipped".to_owned(),
            reason_code: reason.to_owned(),
            changed: false,
            adapted: false,
        });
    }

    /// 存储快照查询（手动几何内存快照，热路径不读库）。
    pub fn get_auto_fit_manual_geometry(&self, app_key: &str) -> Option<ManualGeometry> {
        self.inner.store.get_manual_geometry(app_key)
    }

    /// 保存手动几何（先落库成功才更新内存快照，#166 语义）。
    pub fn put_auto_fit_manual_geometry(
        &self,
        record: &ManualGeometry,
    ) -> Result<ManualGeometry, StoreError> {
        self.inner.store.put_manual_geometry(record)
    }

    /// 验收装配：指定被观察进程（`None`=全部进程，生产默认）。
    pub(crate) fn set_auto_fit_watched_pid(&self, pid: Option<u32>) {
        let mut guard = match self.inner.auto_fit.watched_pid.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = pid;
    }

    /// 当前验收装配被观察进程。
    pub(crate) fn auto_fit_watched_pid(&self) -> Option<u32> {
        match self.inner.auto_fit.watched_pid.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// 自动适配撤销：恢复模式由撤销服务按组记录（不还原含重试轮）；
    /// 不还原写入前经后端钩子登记自写保护（在恢复循环内逐项执行）。
    /// 无绑定入口：执行后与 undo_last 同步提示相位（#170）。
    pub fn execute_auto_fit_undo_last(&self) -> Result<UndoState, IpcError> {
        self.execute_undo_last()
    }
}

/// 非 Windows 托盘切换桩：无观察运行时，只切换授权内的原始开关位
/// （产品仅支持 Windows，此路只为全 workspace 编译，动窗路径恒拒绝）。
#[cfg(not(windows))]
impl AppRuntime<super::ProductionWindowBackend, super::RealStore> {
    pub fn toggle_auto_fit_from_tray(&self) -> bool {
        if !self.auto_fit_authorized() {
            return false;
        }
        self.set_auto_fit_dev_enabled(!self.is_auto_fit_dev_enabled())
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    #[cfg(windows)]
    fn retire_observer(&self) -> bool {
        let handle = self
            .inner
            .auto_fit
            .observation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut handle) = handle {
            if let Err(error) = handle.shutdown() {
                self.inner.logger.log(&format!(
                    "auto_fit observation shutdown failed reason={error}"
                ));
                return false;
            }
        }
        true
    }
}
