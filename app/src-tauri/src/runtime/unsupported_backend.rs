//! 非 Windows 占位窗口后端：所有动窗路径 Fail-Closed（本产品仅支持 Windows）。

use super::demo_actions;

#[cfg(not(windows))]
pub struct UnsupportedWindowBackend;

#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedSnapshot {
    pub key: u64,
}

#[cfg(not(windows))]
impl demo_actions::WindowBackend for UnsupportedWindowBackend {
    type Identity = u64;
    type Snapshot = UnsupportedSnapshot;

    fn is_pm_v2(&self) -> bool {
        false
    }
    fn snapshot_foreground(&self) -> demo_actions::ForegroundRt<Self::Snapshot> {
        demo_actions::ForegroundRt::NoForeground
    }
    fn identity_of(&self, snapshot: &Self::Snapshot) -> Self::Identity {
        snapshot.key
    }
    fn snapshot_info(&self, _snapshot: &Self::Snapshot) -> demo_actions::SnapshotInfo {
        demo_actions::SnapshotInfo {
            pre_visible: None,
            show_cmd: 0,
        }
    }
    fn check_privacy(
        &self,
        _snapshot: &Self::Snapshot,
        _local_only: &[String],
    ) -> demo_actions::PrivacyRt {
        demo_actions::PrivacyRt::RefusedUnverifiable {
            reason_code: "unsupported_platform".to_owned(),
        }
    }
    fn check_elevation(&self, _snapshot: &Self::Snapshot) -> demo_actions::ElevationRt {
        demo_actions::ElevationRt::Blocked {
            reason_code: "unsupported_platform".to_owned(),
        }
    }
    fn work_area(
        &self,
        _snapshot: &Self::Snapshot,
    ) -> Result<wm_core::frame_geometry::Rect, String> {
        Err("unsupported_platform".to_owned())
    }
    fn write_snapshot(
        &self,
        _snapshot: &Self::Snapshot,
        _target: wm_core::frame_geometry::Rect,
    ) -> demo_actions::WriteSummary {
        demo_actions::WriteSummary {
            counts_as_affected: false,
            outcome_kind: "unsupported".to_owned(),
            reason_code: "unsupported_platform".to_owned(),
            actual: None,
        }
    }
    fn restore_snapshot(&self, _snapshot: &Self::Snapshot) -> demo_actions::RestoreSummary {
        demo_actions::RestoreSummary {
            succeeded: false,
            reason_code: "unsupported_platform".to_owned(),
        }
    }
}
