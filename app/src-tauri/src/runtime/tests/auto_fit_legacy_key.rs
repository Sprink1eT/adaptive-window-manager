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
    discovers_new_key_at(runtime, 950)
}

/// 不经迁移入口的直接发现：仅当策略缓存已有新键记录时才提案。
fn discovers_new_key_at(runtime: &FakeRuntime, appeared_at_ms: u64) -> bool {
    runtime
        .auto_fit_discover(
            new_key_gate(301),
            NewWindowOrigin::NewlyAppeared,
            appeared_at_ms,
            appeared_at_ms + 10,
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
        None,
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
            None,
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
    // 用水位之后出现的窗口直接探测缓存：若被错误预热，这里会命中。
    assert!(
        !discovers_new_key_at(&runtime, 1050),
        "迁移被拒时策略缓存不得预热"
    );

    // 水位后的独立合格新窗仍先迁移再判定，首窗即命中。
    assert!(observe(304, 1100, 1110).is_some());
    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 800))
    );
}

/// 交错用例的安全时限：只防测试挂死，不参与判定先后。
const SAFETY: std::time::Duration = std::time::Duration::from_secs(5);

/// 在 FakeStore 读或写指定键处装一次性停靠点，返回（已进入通知, 放行发送端）。
fn gate_store(
    slot: &std::sync::Mutex<Option<super::StoreGate>>,
    app_key: &str,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *slot.lock().unwrap() = Some(super::StoreGate {
        app_key: app_key.to_owned(),
        entered: entered_tx,
        release: release_rx,
    });
    (entered_rx, release_tx)
}

/// 在独立线程走观察入口（同观察线程：先资格检查与迁移，再发现）。
fn spawn_create(
    runtime: &FakeRuntime,
    generation: u64,
    window_raw: u64,
    times: (u64, u64),
) -> std::thread::JoinHandle<bool> {
    let runtime = runtime.clone();
    std::thread::spawn(move || {
        runtime
            .auto_fit_discover_observed(
                generation,
                new_key_gate(window_raw),
                NewWindowOrigin::NewlyAppeared,
                times,
                FakeIdentity(7),
                Some(NEW_KEY.to_owned()),
                Some(LEGACY_KEY),
                None,
            )
            .is_some()
    })
}

/// 资格检查与旧键落库须与暂停/恢复串行：CREATE 停在落库路径内时，
/// 暂停切换不得越过它推进水位。用探针取得同步证据而非等固定时长：
/// 切换线程到达串行锁时报告锁是否被占（须等待）还是可直接越过。
#[test]
fn pause_resume_cannot_slip_between_eligibility_check_and_migration() {
    use std::sync::mpsc;

    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let (_, generation) = runtime.auto_fit_switch();
    let (entered, release) = gate_store(&rig.store.get_gate, NEW_KEY);
    let create = spawn_create(&runtime, generation, 305, (950, 960));
    entered
        .recv_timeout(SAFETY)
        .expect("CREATE 应已通过资格检查并停在落库路径");

    let (probe_tx, probe_rx) = mpsc::channel();
    *runtime.inner.auto_fit.admission_probe.lock().unwrap() = Some(probe_tx);
    let toggle_runtime = runtime.clone();
    let toggler =
        std::thread::spawn(move || toggle_runtime.toggle_pause() && toggle_runtime.toggle_pause());
    // 探针只在切换线程真正进入暂停切换、到达串行锁时发出，先后由锁状态决定。
    let waited = probe_rx
        .recv_timeout(SAFETY)
        .expect("切换线程应已开始并到达迁移/水位串行锁");
    // 若在等待，则在放行前暂停标志与水位都不可能被改。
    let paused_meanwhile = runtime.auto_fit_paused();
    release.send(()).unwrap();
    // 放行后：该 CREATE 在暂停之前合格，迁移先于水位推进；其后的发现检查仍可拒绝。
    let _ = create.join().unwrap();
    assert!(toggler.join().unwrap(), "暂停与恢复随后都应完成");
    assert!(waited, "资格检查后、落库前，暂停切换必须等待而不能越过");
    assert!(!paused_meanwhile, "落库完成前暂停标志不得改变");
    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 800)),
        "合格时已准入的迁移照常落库"
    );
    // 水位推进之后到达的、水位前出现的迟到 CREATE 不得再产生任何副作用。
    let puts_before = rig
        .store
        .manual_puts
        .load(std::sync::atomic::Ordering::SeqCst);
    assert!(!spawn_create(&runtime, generation, 306, (951, 1010))
        .join()
        .unwrap());
    assert_eq!(
        rig.store
            .manual_puts
            .load(std::sync::atomic::Ordering::SeqCst),
        puts_before
    );
}

/// 迁移落库被存储阻塞（SQLite 忙等、磁盘慢）时，主线程托盘入口只登记意图，
/// 绝不等存储：两类切换登记与快照读取都须在存储放行前返回。
#[test]
fn tray_requests_return_while_migration_write_is_blocked() {
    use std::sync::mpsc;

    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&record(LEGACY_KEY, 800))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let (_, generation) = runtime.auto_fit_switch();
    let (entered, release) = gate_store(&rig.store.put_gate, NEW_KEY);
    let create = spawn_create(&runtime, generation, 307, (950, 960));
    entered
        .recv_timeout(SAFETY)
        .expect("CREATE 应已准入并停在新键写入");

    let main = runtime.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let main_thread = std::thread::spawn(move || {
        main.request_auto_fit_toggle();
        main.request_pause_toggle();
        let _ = main.tray_refresh_snapshot();
        done_tx.send(()).unwrap();
    });
    // 写入在整个等待期内都停着：登记若需等存储，必然超过安全时限。
    // 放行前本线程不碰任何运行时锁，失败时也只报错不挂死。
    let returned = done_rx.recv_timeout(SAFETY);
    release.send(()).unwrap();
    main_thread.join().unwrap();
    let _ = create.join().unwrap();
    returned.expect("存储写入未放行时，主线程托盘登记必须已返回");
    // 后台线程随后按序处理两次登记：暂停生效、开关关闭，已准入的迁移照常落库。
    runtime.stop_tray_toggles();
    assert!(runtime.auto_fit_paused());
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert_eq!(
        rig.store.get_manual_geometry(NEW_KEY),
        Some(record(NEW_KEY, 800))
    );
}
