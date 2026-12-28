use super::{FirstPlacementState, HashMap, PreparedEntry};
use std::sync::Mutex;

pub(super) fn refresh_cache(
    state: &Mutex<FirstPlacementState>,
    prepare: impl FnOnce() -> HashMap<String, PreparedEntry>,
) -> usize {
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
    let version = {
        let fp = lock();
        if !fp.enabled {
            return 0;
        }
        (fp.generation, fp.cache_revision)
    };
    let prepared = prepare();
    let mut fp = lock();
    // 开关重置、手动接管或另一轮刷新已先发布，都不能再写入旧快照。
    if !fp.enabled || (fp.generation, fp.cache_revision) != version {
        return 0;
    }
    fp.cache_revision = fp.cache_revision.saturating_add(1);
    fp.monitors = prepared;
    fp.monitors.len()
}

#[cfg(test)]
mod tests {
    use super::super::{build_prepared_monitors, DesktopWindowRt, DisplayState, Rect};
    use super::*;

    fn snapshot(key: &str) -> HashMap<String, PreparedEntry> {
        build_prepared_monitors(vec![DesktopWindowRt {
            identity: (),
            monitor_key: key.to_owned(),
            work_area: Rect {
                x: 0,
                y: 0,
                width: 1440,
                height: 900,
            },
            visible_frame: Rect {
                x: 80,
                y: 160,
                width: 880,
                height: 680,
            },
            display_state: DisplayState::Normal,
        }])
    }

    #[test]
    fn stale_snapshot_cannot_publish_or_advance_revision() {
        // 在枚举回调中插入状态变化，确定性复现锁外竞态，不依赖线程调度。
        for (generation, revision) in [(0, 1), (1, 0), (2, 2)] {
            let state = Mutex::new(FirstPlacementState {
                enabled: true,
                ..Default::default()
            });
            let count = refresh_cache(&state, || {
                let mut current = state.try_lock().expect("枚举必须在锁外");
                current.generation = generation;
                current.cache_revision = revision;
                snapshot("old")
            });
            let current = state.lock().unwrap();
            assert_eq!(count, 0);
            assert_eq!(current.cache_revision, revision);
            assert!(current.monitors.is_empty());
        }
    }

    #[test]
    fn faster_refresh_wins_and_disabled_cache_skips_enumeration() {
        let state = Mutex::new(FirstPlacementState::default());
        assert_eq!(refresh_cache(&state, || panic!("disabled")), 0);
        state.lock().unwrap().enabled = true;
        let count = refresh_cache(&state, || {
            assert_eq!(refresh_cache(&state, || snapshot("new")), 1);
            snapshot("old")
        });
        let current = state.lock().unwrap();
        assert_eq!(count, 0);
        assert_eq!(current.cache_revision, 1);
        assert!(current.monitors.contains_key("new"));
        assert!(!current.monitors.contains_key("old"));
    }
}
