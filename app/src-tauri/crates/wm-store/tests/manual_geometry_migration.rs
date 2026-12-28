//! 手动几何 schema 迁移与锁竞争测试（#166）：v1 无损升级、迁移回滚、
//! 未来版本拒绝、外部写锁下内存快照立即可读且写失败不污染快照。

mod common;

use std::time::{Duration, Instant};

use rusqlite::Connection;
use wm_core::hotkey::HotkeyCombo;
use wm_store::{
    AppSettings, AutoFitOnboarding, HotkeyAction, ManualGeometry, MotionLevel, SettingsStore,
    StoreError, WindowBackground,
};

use common::TempDir;

fn sample(app_key: &str) -> ManualGeometry {
    ManualGeometry {
        app_key: app_key.to_string(),
        offset_x: -100,
        offset_y: 24,
        width: 800,
        height: 600,
        dpi: 96,
        monitor_key: "monitor-9f27c1a4".to_string(),
    }
}

/// 按 v1 时期 schema（`CREATE_TABLES_SQL` 升级前形态）手工建库并写入非默认数据。
fn create_v1_db(path: &std::path::Path) {
    let conn = Connection::open(path).expect("建 v1 库");
    conn.execute_batch(
        "CREATE TABLE app_settings (\
            id INTEGER PRIMARY KEY CHECK (id = 1), \
            window_background TEXT NOT NULL, \
            motion_level TEXT NOT NULL, \
            updated_at_ms INTEGER NOT NULL\
        ); \
        CREATE TABLE hotkey_bindings (\
            action TEXT PRIMARY KEY, \
            chord TEXT NULL, \
            updated_at_ms INTEGER NOT NULL\
        ); \
        CREATE TABLE privacy_apps (\
            app_id TEXT PRIMARY KEY\
        ); \
        CREATE TABLE legacy_import_meta (\
            source TEXT PRIMARY KEY, \
            status TEXT NOT NULL, \
            imported_at_ms INTEGER NOT NULL, \
            imported_count INTEGER NOT NULL, \
            warning_count INTEGER NOT NULL\
        ); \
        INSERT INTO app_settings (id, window_background, motion_level, updated_at_ms) \
            VALUES (1, 'acrylic', 'reduced', 111); \
        INSERT INTO hotkey_bindings (action, chord, updated_at_ms) \
            VALUES ('fit', NULL, 100), ('save', 'Ctrl+Alt+S', 100); \
        INSERT INTO privacy_apps (app_id) VALUES ('weixin.exe'), ('custom-app.exe'); \
        PRAGMA user_version = 1;",
    )
    .expect("写入 v1 数据");
}

fn user_version(path: &std::path::Path) -> i64 {
    let raw = Connection::open(path).expect("原始连接读版本号");
    raw.query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("读 user_version")
}

#[test]
fn v1库升级后设置热键隐私无损可读() {
    let dir = TempDir::new("manual-migrate-v1");
    let db_path = dir.path().join("adaptive-wm.db");
    create_v1_db(&db_path);
    {
        let mut store = SettingsStore::open(&db_path).expect("v1 库应增量迁移打开");
        assert_eq!(
            store.get_settings().expect("读升级后设置"),
            AppSettings {
                window_background: WindowBackground::Acrylic,
                motion_level: MotionLevel::Reduced,
                auto_fit_onboarding: AutoFitOnboarding::Unseen,
            }
        );
        let table = store.get_hotkey_bindings().expect("读升级后热键表");
        // fit 升级前显式解绑（chord=NULL），升级后必须仍为解绑，不得复活默认键。
        assert_eq!(table.get(&HotkeyAction::Fit), Some(&None));
        assert_eq!(
            table.get(&HotkeyAction::Save).and_then(|c| *c),
            Some(HotkeyCombo::parse_persistent("Ctrl+Alt+S").expect("解析保存组合"))
        );
        assert_eq!(
            store.get_local_only_apps().expect("读升级后隐私名单"),
            vec!["wechat.exe", "weixin.exe", "custom-app.exe"]
        );
        let off = store.get_tray_memory().unwrap();
        assert_eq!(off.grant(), wm_store::TrayGrant::Off);
        store
            .change_tray_memory(&off, wm_store::TrayChange::Remember)
            .unwrap();
        assert!(store.list_manual_geometry().is_empty());
        store
            .put_manual_geometry(&sample("app-alpha-001"))
            .expect("升级后应可写手动几何");
    }
    assert_eq!(
        user_version(&db_path),
        i64::from(wm_store::CURRENT_SCHEMA_VERSION)
    );
    let reopened = SettingsStore::open(&db_path).expect("重开已迁移库");
    assert_eq!(
        reopened.get_manual_geometry("app-alpha-001"),
        Some(sample("app-alpha-001"))
    );
}

#[test]
fn 迁移事务失败回滚不留半截库() {
    let dir = TempDir::new("manual-migrate-rollback");
    let db_path = dir.path().join("adaptive-wm.db");
    create_v1_db(&db_path);
    {
        // 同名异构表模拟半截迁移残留：迁移建表必失败且整事务回滚。
        let raw = Connection::open(&db_path).expect("预置冲突表");
        raw.execute_batch("CREATE TABLE manual_geometry (x TEXT PRIMARY KEY);")
            .expect("建冲突表");
    }
    match SettingsStore::open(&db_path) {
        Err(StoreError::Sqlite(_)) => {}
        Err(other) => panic!("应为 Sqlite 错误，实际 {other:?}"),
        Ok(_) => panic!("冲突残留下迁移应失败却成功打开"),
    }
    assert_eq!(user_version(&db_path), 1, "失败后版本号不得前进");
    let raw = Connection::open(&db_path).expect("原始连接核查回滚结果");
    let background: String = raw
        .query_row(
            "SELECT window_background FROM app_settings WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .expect("既有设置行应完好");
    assert_eq!(background, "acrylic");
    let columns: Vec<String> = {
        let mut stmt = raw
            .prepare("PRAGMA table_info(manual_geometry)")
            .expect("读冲突表结构");
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .expect("查表信息")
            .collect::<Result<Vec<_>, _>>()
            .expect("收列名");
        rows
    };
    assert_eq!(columns, vec!["x".to_string()], "冲突表不得被迁移改写");
    drop(raw);
    // 处置残留后重试应干净完成迁移且数据仍在。
    let raw = Connection::open(&db_path).expect("原始连接删冲突表");
    raw.execute_batch("DROP TABLE manual_geometry;")
        .expect("删冲突表");
    drop(raw);
    let store = SettingsStore::open(&db_path).expect("处置后重试迁移应成功");
    assert_eq!(
        store
            .get_settings()
            .expect("读重试后设置")
            .window_background,
        WindowBackground::Acrylic
    );
    assert!(store.list_manual_geometry().is_empty());
}

#[test]
fn v1到v3第二步失败时保留v2版本以便重试() {
    let dir = TempDir::new("manual-migrate-v1-v3-failure");
    let db_path = dir.path().join("adaptive-wm.db");
    create_v1_db(&db_path);
    {
        let raw = Connection::open(&db_path).expect("预置新列");
        raw.execute_batch(
            "ALTER TABLE app_settings ADD COLUMN auto_fit_onboarding TEXT NOT NULL DEFAULT 'unseen';",
        )
        .expect("预置 v3 列");
    }
    match SettingsStore::open(&db_path) {
        Err(StoreError::Sqlite(_)) => {}
        Err(other) => panic!("重复 v3 列应为 Sqlite 错误，实际 {other:?}"),
        Ok(_) => panic!("v2→v3 失败时不应成功打开"),
    }
    assert_eq!(user_version(&db_path), 2, "v1→v2 成功后必须保留 v2 版本");
    Connection::open(&db_path)
        .unwrap()
        .execute_batch("ALTER TABLE app_settings DROP COLUMN auto_fit_onboarding;")
        .unwrap();
    let mut store = SettingsStore::open(&db_path).expect("从 v2 重试");
    let mut settings = store.get_settings().unwrap();
    assert_eq!(settings.window_background, WindowBackground::Acrylic);
    assert_eq!(settings.motion_level, MotionLevel::Reduced);
    assert_eq!(settings.auto_fit_onboarding, AutoFitOnboarding::Unseen);
    assert_eq!(user_version(&db_path), 3);
    settings.auto_fit_onboarding = AutoFitOnboarding::Enabled;
    store.set_settings(settings).unwrap();
    drop(store);
    assert_eq!(
        SettingsStore::open(&db_path)
            .unwrap()
            .get_settings()
            .unwrap(),
        settings
    );
}

#[test]
fn onboarding_readback_mismatch_rolls_back_before_commit() {
    let dir = TempDir::new("onboarding-readback");
    let db_path = dir.path().join("adaptive-wm.db");
    let mut store = SettingsStore::open(&db_path).unwrap();
    let original = store.get_settings().unwrap();
    Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER stale_choice AFTER UPDATE ON app_settings BEGIN
             UPDATE app_settings SET auto_fit_onboarding = 'kept_off' WHERE id = 1;
         END;",
        )
        .unwrap();
    assert!(store
        .set_settings(AppSettings {
            auto_fit_onboarding: AutoFitOnboarding::Enabled,
            ..original
        })
        .is_err());
    assert_eq!(store.get_settings().unwrap(), original);
}

#[test]
fn 高于当前版本的库被拒绝() {
    let dir = TempDir::new("manual-future-version");
    let db_path = dir.path().join("future.db");
    {
        let conn = Connection::open(&db_path).expect("建未来版本库");
        conn.execute_batch("PRAGMA user_version = 4; CREATE TABLE t (x INTEGER);")
            .expect("写入未来版本标记");
    }
    match SettingsStore::open(&db_path) {
        Err(StoreError::UnsupportedSchemaVersion { found }) => assert_eq!(found, 4),
        Err(other) => panic!("应为 UnsupportedSchemaVersion，实际 {other:?}"),
        Ok(_) => panic!("未来版本库应被拒绝却成功打开"),
    }
}

#[test]
fn 外部写锁下快照立即可读且写失败不污染() {
    let dir = TempDir::new("manual-lock-contention");
    let db_path = dir.path().join("adaptive-wm.db");
    let first = sample("app-alpha-001");
    let second = ManualGeometry {
        offset_x: 10,
        offset_y: 20,
        width: 640,
        height: 480,
        dpi: 144,
        ..sample("app-alpha-001")
    };
    let mut store = SettingsStore::open(&db_path).expect("开库");
    store.put_manual_geometry(&first).expect("写第一版几何");
    // 外部连接持写锁（BEGIN IMMEDIATE 的 RESERVED 锁）制造 SQLITE_BUSY 竞争。
    let locker = Connection::open(&db_path).expect("外部连接");
    locker
        .execute_batch("BEGIN IMMEDIATE;")
        .expect("外部持写锁");
    let started = Instant::now();
    let hit = store.get_manual_geometry("app-alpha-001");
    let elapsed = started.elapsed();
    assert_eq!(hit, Some(first.clone()));
    assert!(
        elapsed < Duration::from_secs(2),
        "快照读取不应被写锁的 busy_timeout 阻塞，实际耗时 {elapsed:?}"
    );
    // 写路径在锁下应合理报错（等待预算耗尽后失败），且绝不污染内存快照。
    match store.put_manual_geometry(&second) {
        Err(StoreError::Sqlite(_)) => {}
        Err(other) => panic!("锁竞争应为 Sqlite 错误，实际 {other:?}"),
        Ok(_) => panic!("持锁期间写成功，锁竞争未生效"),
    }
    assert_eq!(store.get_manual_geometry("app-alpha-001"), Some(first));
    locker.execute_batch("ROLLBACK;").expect("外部释放写锁");
    drop(locker);
    // 解锁后旧值仍在库内、新写可正常落盘并刷新快照。
    assert_eq!(
        store.put_manual_geometry(&second).expect("解锁后重试写"),
        second
    );
    drop(store);
    let reopened = SettingsStore::open(&db_path).expect("重开核查落盘");
    assert_eq!(reopened.get_manual_geometry("app-alpha-001"), Some(second));
}
