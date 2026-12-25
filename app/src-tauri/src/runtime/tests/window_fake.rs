//! Fake 窗口后端：状态全部由测试注入，断言面只含不透明标识与矩形。

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use wm_core::frame_geometry::Rect;

use super::super::demo_actions::{
    AutoFitProbeError, AutoFitProbeRt, DesktopWindowRt, ElevationRt, ForegroundRt, MonitorRt,
    PrivacyRt, RestoreSummary, SnapshotInfo, WindowBackend, WriteSummary,
};
use wm_core::auto_fit_policy::{AppId, DisplayState};

/// Fake 窗口身份：数值仅测试内可见，绝不进日志/事件断言面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FakeIdentity(pub u64);

/// Fake 快照：进程名、写前框与 showCmd 均由测试设定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FakeSnapshot {
    pub identity: FakeIdentity,
    pub process_name: String,
    pub pre_visible: Option<Rect>,
    pub show_cmd: u32,
}

impl FakeSnapshot {
    pub fn new(id: u64, process_name: &str, pre: Rect) -> Self {
        Self {
            identity: FakeIdentity(id),
            process_name: process_name.to_owned(),
            pre_visible: Some(pre),
            show_cmd: 1,
        }
    }
}

/// Fake 窗口后端的可变状态（测试通过 `Arc` 布防与断言）。
pub(crate) struct FakeWinState {
    pub pm_v2: bool,
    pub foreground: ForegroundRt<FakeSnapshot>,
    pub privacy_unverifiable: bool,
    pub elevation_blocked: Option<String>,
    pub work_area: Result<Rect, String>,
    pub write_summary: WriteSummary,
    /// 为 true 时不把 `write_summary.actual == None` 自动补成目标框（用于测试缺失回读）。
    pub preserve_none_actual: bool,
    /// 为 true 时在 `write_snapshot_no_restore` 成功时同步回写快照与桌面列表可见框。
    pub echo_target_on_write: bool,
    /// 快照是否满足可信 DWM 可见框（001-A R2-A 回归注入）。
    pub trusted_dwm_frame: bool,
    pub restore_results: BTreeMap<u64, RestoreSummary>,
    pub snapshot_calls: usize,
    pub privacy_calls: usize,
    pub write_calls: Vec<(u64, Rect)>,
    pub restore_calls: Vec<u64>,
    // 自动适配面（#168）：按身份现查、探针、显示器枚举与时钟均由状态注入。
    pub by_identity: BTreeMap<u64, FakeSnapshot>,
    pub probe_result: Result<AutoFitProbeRt, AutoFitProbeError>,
    pub monitors: Vec<MonitorRt>,
    pub monitor: Option<MonitorRt>,
    pub desktop_windows: Option<Vec<DesktopWindowRt<FakeIdentity>>>,
    /// 写后立即替换桌面列表，用于复现写后回读成功但枚举不一致的场景。
    pub post_write_desktop_windows: Option<Vec<DesktopWindowRt<FakeIdentity>>>,
    pub tick: u64,
    pub write_no_restore_calls: Vec<(u64, Rect)>,
    pub restore_no_restore_calls: Vec<u64>,
    pub mark_calls: Vec<u64>,
    pub mark_result: bool,
    /// 阻塞发生在替身状态锁外，分别模拟标记、写入和恢复等待外部窗口。
    pub mark_gate: Option<Arc<RestoreGate>>,
    pub work_area_gate: Option<Arc<RestoreGate>>,
    pub write_gate: Option<Arc<RestoreGate>>,
    pub restore_gate: Option<Arc<RestoreGate>>,
}

impl Default for FakeWinState {
    fn default() -> Self {
        Self {
            pm_v2: true,
            foreground: ForegroundRt::Captured(FakeSnapshot::new(
                7,
                "notepad.exe",
                Rect {
                    x: 100,
                    y: 100,
                    width: 800,
                    height: 600,
                },
            )),
            privacy_unverifiable: false,
            elevation_blocked: None,
            work_area: Ok(Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            }),
            write_summary: WriteSummary {
                counts_as_affected: true,
                outcome_kind: "succeeded".to_owned(),
                reason_code: "succeeded".to_owned(),
                actual: None,
            },
            preserve_none_actual: false,
            echo_target_on_write: false,
            trusted_dwm_frame: true,
            restore_results: BTreeMap::new(),
            snapshot_calls: 0,
            privacy_calls: 0,
            write_calls: Vec::new(),
            restore_calls: Vec::new(),
            by_identity: BTreeMap::new(),
            probe_result: Ok(AutoFitProbeRt {
                app_id: AppId::new(42).expect("42 必为有效 AppId"),
                app_key_text: Some("app_test".to_owned()),
                rect: Some(Rect {
                    x: 50,
                    y: 50,
                    width: 400,
                    height: 300,
                }),
                display_state: DisplayState::Normal,
            }),
            monitors: vec![MonitorRt {
                monitor_key: "mon_main".to_owned(),
                work_area: Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1040,
                },
                dpi: Some(96),
            }],
            monitor: Some(MonitorRt {
                monitor_key: "mon_main".to_owned(),
                work_area: Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1040,
                },
                dpi: Some(96),
            }),
            desktop_windows: None,
            post_write_desktop_windows: None,
            tick: 1000,
            write_no_restore_calls: Vec::new(),
            restore_no_restore_calls: Vec::new(),
            mark_calls: Vec::new(),
            mark_result: true,
            mark_gate: None,
            work_area_gate: None,
            write_gate: None,
            restore_gate: None,
        }
    }
}

/// 恢复门闩（#170 并发回归）：恢复线程进入时置 entered 并阻塞至测试放行，
/// 使测试能在恢复进行中确定性地发起并发调用而非靠时序猜测。
pub(crate) struct RestoreGate {
    inner: Arc<(Mutex<RestoreGateState>, Condvar)>,
}

#[derive(Default)]
struct RestoreGateState {
    entered: bool,
    released: bool,
}

impl RestoreGate {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new((Mutex::new(RestoreGateState::default()), Condvar::new())),
        })
    }

    /// 恢复线程入口：标记进入并等放行（放行后不再阻塞）。
    fn enter_restore(&self) {
        let (lock, cond) = &*self.inner;
        let mut state = lock.lock().unwrap();
        state.entered = true;
        cond.notify_all();
        while !state.released {
            state = cond.wait(state).unwrap();
        }
    }

    /// 测试线程等待恢复进入，超时返回 false（调用方断言失败而非挂死）。
    pub(crate) fn wait_entered(&self, timeout: Duration) -> bool {
        let (lock, cond) = &*self.inner;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap();
        while !state.entered {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let (next, _) = cond.wait_timeout(state, left).unwrap();
            state = next;
        }
        true
    }

    /// 放行恢复线程。
    pub(crate) fn release(&self) {
        let (lock, cond) = &*self.inner;
        lock.lock().unwrap().released = true;
        cond.notify_all();
    }
}

/// Fake 窗口后端：隐私比对复刻 basename 规则，其余结论皆由状态注入。
pub(crate) struct FakeWindowBackend {
    pub state: Arc<Mutex<FakeWinState>>,
}

impl FakeWindowBackend {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeWinState::default())),
        }
    }
    fn basename(name: &str) -> String {
        name.rsplit(['\\', '/'])
            .next()
            .unwrap_or(name)
            .to_ascii_lowercase()
    }
}

impl WindowBackend for FakeWindowBackend {
    type Identity = FakeIdentity;
    type Snapshot = FakeSnapshot;

    fn is_pm_v2(&self) -> bool {
        self.state.lock().unwrap().pm_v2
    }
    fn snapshot_foreground(&self) -> ForegroundRt<Self::Snapshot> {
        let mut state = self.state.lock().unwrap();
        state.snapshot_calls += 1;
        match &state.foreground {
            ForegroundRt::Captured(snapshot) => ForegroundRt::Captured(snapshot.clone()),
            ForegroundRt::NoForeground => ForegroundRt::NoForeground,
            ForegroundRt::SelfProcess => ForegroundRt::SelfProcess,
            ForegroundRt::Error(code) => ForegroundRt::Error(code.clone()),
        }
    }
    fn identity_of(&self, snapshot: &Self::Snapshot) -> Self::Identity {
        snapshot.identity
    }
    fn snapshot_info(&self, snapshot: &Self::Snapshot) -> SnapshotInfo {
        SnapshotInfo {
            pre_visible: snapshot.pre_visible,
            show_cmd: snapshot.show_cmd,
        }
    }
    fn check_privacy(&self, snapshot: &Self::Snapshot, local_only: &[String]) -> PrivacyRt {
        let mut state = self.state.lock().unwrap();
        state.privacy_calls += 1;
        if state.privacy_unverifiable {
            return PrivacyRt::RefusedUnverifiable {
                reason_code: "query_failed".to_owned(),
            };
        }
        let name = Self::basename(&snapshot.process_name);
        let hit = ["wechat.exe", "weixin.exe"].contains(&name.as_str())
            || local_only.iter().any(|app| Self::basename(app) == name);
        if hit {
            PrivacyRt::SkippedPrivacyApp
        } else {
            PrivacyRt::Allowed
        }
    }
    fn check_elevation(&self, _snapshot: &Self::Snapshot) -> ElevationRt {
        match &self.state.lock().unwrap().elevation_blocked {
            Some(code) => ElevationRt::Blocked {
                reason_code: code.clone(),
            },
            None => ElevationRt::Writable,
        }
    }
    fn work_area(&self, _snapshot: &Self::Snapshot) -> Result<Rect, String> {
        let gate = self.state.lock().unwrap().work_area_gate.clone();
        if let Some(gate) = gate {
            gate.enter_restore();
        }
        self.state.lock().unwrap().work_area.clone()
    }
    fn write_snapshot(&self, snapshot: &Self::Snapshot, target: Rect) -> WriteSummary {
        let gate = self.state.lock().unwrap().write_gate.clone();
        if let Some(gate) = gate {
            gate.enter_restore();
        }
        let mut state = self.state.lock().unwrap();
        state.write_calls.push((snapshot.identity.0, target));
        let mut summary = state.write_summary.clone();
        if !state.preserve_none_actual && summary.actual.is_none() {
            summary.actual = Some(target);
        }
        summary
    }
    fn restore_snapshot(&self, snapshot: &Self::Snapshot) -> RestoreSummary {
        let mut state = self.state.lock().unwrap();
        state.restore_calls.push(snapshot.identity.0);
        state
            .restore_results
            .get(&snapshot.identity.0)
            .cloned()
            .unwrap_or(RestoreSummary {
                succeeded: true,
                reason_code: "succeeded".to_owned(),
            })
    }

    fn snapshot_by_identity(&self, identity: &Self::Identity) -> Option<Self::Snapshot> {
        self.state
            .lock()
            .unwrap()
            .by_identity
            .get(&identity.0)
            .cloned()
    }

    fn probe_auto_fit(
        &self,
        _identity: &Self::Identity,
        _local_only: &[String],
    ) -> Result<AutoFitProbeRt, AutoFitProbeError> {
        self.state.lock().unwrap().probe_result.clone()
    }

    fn monitor_of_snapshot(&self, _snapshot: &Self::Snapshot) -> Option<MonitorRt> {
        self.state.lock().unwrap().monitor.clone()
    }

    fn snapshot_has_trusted_dwm_frame(&self, _snapshot: &Self::Snapshot) -> bool {
        self.state.lock().unwrap().trusted_dwm_frame
    }

    fn enumerate_monitors(&self) -> Vec<MonitorRt> {
        self.state.lock().unwrap().monitors.clone()
    }

    fn enumerate_desktop_windows(&self) -> Option<Vec<DesktopWindowRt<Self::Identity>>> {
        self.state.lock().unwrap().desktop_windows.clone()
    }

    fn write_snapshot_no_restore(&self, snapshot: &Self::Snapshot, target: Rect) -> WriteSummary {
        let gate = self.state.lock().unwrap().write_gate.clone();
        if let Some(gate) = gate {
            gate.enter_restore();
        }
        let mut state = self.state.lock().unwrap();
        state
            .write_no_restore_calls
            .push((snapshot.identity.0, target));
        let mut summary = state.write_summary.clone();
        if state.echo_target_on_write
            && summary.outcome_kind == "succeeded"
            && !state.preserve_none_actual
        {
            summary.actual = Some(target);
            if let Some(snap) = state.by_identity.get_mut(&snapshot.identity.0) {
                snap.pre_visible = Some(target);
            }
            let monitor = state.monitor.clone();
            if let Some(windows) = state.desktop_windows.as_mut() {
                let mut found = false;
                for w in windows.iter_mut() {
                    if w.identity == snapshot.identity {
                        w.visible_frame = target;
                        found = true;
                    }
                }
                if !found {
                    if let Some(mon) = monitor {
                        windows.push(DesktopWindowRt {
                            identity: snapshot.identity,
                            monitor_key: mon.monitor_key,
                            work_area: mon.work_area,
                            visible_frame: target,
                            display_state: DisplayState::Normal,
                        });
                    }
                }
            }
        } else if !state.preserve_none_actual && summary.actual.is_none() {
            summary.actual = Some(target);
        }
        if let Some(windows) = state.post_write_desktop_windows.take() {
            state.desktop_windows = Some(windows);
        }
        summary
    }

    fn restore_snapshot_no_restore(&self, snapshot: &Self::Snapshot) -> RestoreSummary {
        let (gate, summary) = {
            let mut state = self.state.lock().unwrap();
            state.restore_no_restore_calls.push(snapshot.identity.0);
            let summary = state
                .restore_results
                .get(&snapshot.identity.0)
                .cloned()
                .unwrap_or(RestoreSummary {
                    succeeded: true,
                    reason_code: "succeeded".to_owned(),
                });
            (state.restore_gate.clone(), summary)
        };
        // 门闩在释放状态锁之后进入：阻塞期间测试线程仍可读写 Fake 状态。
        if let Some(gate) = gate {
            gate.enter_restore();
        }
        summary
    }

    fn tick_ms(&self) -> u64 {
        self.state.lock().unwrap().tick
    }

    fn mark_programmatic_identity(&self, identity: &Self::Identity) -> bool {
        let gate = self.state.lock().unwrap().mark_gate.clone();
        if let Some(gate) = gate {
            gate.enter_restore();
        }
        let mut state = self.state.lock().unwrap();
        state.mark_calls.push(identity.0);
        state.mark_result
    }
}
