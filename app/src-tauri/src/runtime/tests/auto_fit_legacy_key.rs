//! #232 回归：商店包应用改用包应用键后，同一进程当下路径键下的旧记录
//! 只迁移一次到新键；新键已有记录、无旧键或旧键无记录时都不动。

use wm_core::auto_fit_policy::{AppId, GateSnapshot, NewWindowOrigin};
use wm_store::ManualGeometry;

use super::super::{LaunchMode, StorePort};
use super::auto_fit::gate;
use super::window_fake::FakeIdentity;
use super::{build_runtime, FakeRuntime};

const NEW_KEY: &str = "app_fedcba9876543210fedcba9876543210";
const NEW_RAW: u64 = 0xfedc_ba98_7654_3210;
const LEGACY_KEY: &str = "app_0123456789abcdef0123456789abcdef";

fn record(app_key: &str, width: i32) -> ManualGeometry {
    ManualGeometry {
        app_key: app_key.to_owned(),
        offset_x: 10,
        offset_y: 20,
        width,
        height: 600,
        dpi: 96,
        monitor_key: "mon_main".to_owned(),
    }
}

fn new_key_gate(window_raw: u64) -> GateSnapshot {
    GateSnapshot {
        app_id: AppId::new(NEW_RAW).expect("测试 AppId"),
        ..gate(window_raw)
    }
}

fn discovers_new_key(runtime: &FakeRuntime) -> bool {
    runtime
        .auto_fit_discover(
            new_key_gate(301),
            NewWindowOrigin::NewlyAppeared,
            950,
            960,
            FakeIdentity(7),
            Some(NEW_KEY.to_owned()),
        )
        .is_some()
}

#[test]
fn legacy_path_record_is_adopted_once_under_the_packaged_key() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));

    runtime.auto_fit_adopt_legacy_record(301, NEW_KEY, Some(LEGACY_KEY));

    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 800))
    );
    assert_eq!(
        rig.store.get_manual_geometry(LEGACY_KEY),
        Some(record(LEGACY_KEY, 800)),
        "旧行保留，回退到旧版本时仍可命中"
    );
    assert!(discovers_new_key(&runtime), "迁移后新键须立即命中记忆");
    let lines = rig.logger.lines.lock().unwrap();
    assert!(lines
        .iter()
        .any(|line| line == "auto_fit app_key migrated window=301"));
    assert!(
        lines
            .iter()
            .all(|line| !line.contains(LEGACY_KEY) && !line.contains(NEW_KEY)),
        "日志不写键文本"
    );
}

#[test]
fn existing_packaged_record_is_never_overwritten_by_legacy_one() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    rig.store
        .put_manual_geometry(&record(NEW_KEY, 900))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));

    runtime.auto_fit_adopt_legacy_record(301, NEW_KEY, Some(LEGACY_KEY));

    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 900))
    );
}

#[test]
fn nothing_is_migrated_without_a_verified_legacy_record() {
    for legacy in [None, Some(LEGACY_KEY), Some(NEW_KEY)] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        runtime.auto_fit_adopt_legacy_record(301, NEW_KEY, legacy);
        assert_eq!(rig.store.get_manual_geometry(NEW_KEY), None);
        assert!(!discovers_new_key(&runtime), "无旧记录时按无缓存跳过");
    }
}

#[test]
fn observed_new_window_migrates_before_discovery() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let (_, generation) = runtime.auto_fit_switch();
    let pending = runtime.auto_fit_discover_observed(
        generation,
        new_key_gate(302),
        NewWindowOrigin::NewlyAppeared,
        (950, 960),
        FakeIdentity(7),
        Some(NEW_KEY.to_owned()),
        Some(LEGACY_KEY),
    );
    assert!(pending.is_some(), "观察入口须先迁移再判定，首个新窗即命中");
}

#[test]
fn stale_create_before_resume_watermark_leaves_legacy_migration_untouched() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));
    // 暂停再恢复：恢复水位取假时钟当前值（1000），此前出现的 CREATE 一律过期。
    assert!(runtime.toggle_pause());
    assert!(runtime.toggle_pause());
    let (_, generation) = runtime.auto_fit_switch();
    let observe = |window_raw: u64, appeared: u64, observed: u64| {
        runtime.auto_fit_discover_observed(
            generation,
            new_key_gate(window_raw),
            NewWindowOrigin::NewlyAppeared,
            (appeared, observed),
            FakeIdentity(7),
            Some(NEW_KEY.to_owned()),
            Some(LEGACY_KEY),
        )
    };

    // 同代、恢复水位前出现、恢复后才送达：不提案，也不得产生迁移副作用。
    assert!(observe(303, 950, 1010).is_none());
    assert_eq!(rig.store.get_manual_geometry(NEW_KEY), None, "不得落新键行");
    assert!(!rig
        .logger
        .lines
        .lock()
        .unwrap()
        .iter()
        .any(|line| line.contains("app_key migrated")));
    assert!(!discovers_new_key(&runtime), "迁移被拒时策略缓存不得预热");

    // 水位后的独立合格新窗仍先迁移再判定，首窗即命中。
    assert!(observe(304, 1100, 1110).is_some());
    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 800))
    );
}
