//! Fake 窗口后端：状态全部由测试注入，断言面只含不透明标识与矩形。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use wm_core::frame_geometry::Rect;

use super::super::demo_actions::{
    ElevationRt, ForegroundRt, PrivacyRt, RestoreSummary, SnapshotInfo, WindowBackend, WriteSummary,
};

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
    pub restore_results: BTreeMap<u64, RestoreSummary>,
    pub snapshot_calls: usize,
    pub privacy_calls: usize,
    pub write_calls: Vec<(u64, Rect)>,
    pub restore_calls: Vec<u64>,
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
            restore_results: BTreeMap::new(),
            snapshot_calls: 0,
            privacy_calls: 0,
            write_calls: Vec::new(),
            restore_calls: Vec::new(),
        }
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
        self.state.lock().unwrap().work_area.clone()
    }
    fn write_snapshot(&self, snapshot: &Self::Snapshot, target: Rect) -> WriteSummary {
        let mut state = self.state.lock().unwrap();
        state.write_calls.push((snapshot.identity.0, target));
        let mut summary = state.write_summary.clone();
        if summary.actual.is_none() {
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
}
