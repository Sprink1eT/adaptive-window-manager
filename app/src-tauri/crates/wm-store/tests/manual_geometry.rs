//! 手动几何存储测试（#166）：往返、覆盖、键隔离、非法拒绝、损坏行跳过与重启命中。
//! 全部使用隔离临时库，绝不触碰用户实际数据库。

mod common;

use rusqlite::{params, Connection};
use wm_store::{ManualGeometry, SettingsStore, StoreError};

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

fn expect_field_err(result: Result<ManualGeometry, StoreError>, field: &str) {
    match result {
        Err(StoreError::CorruptData { field: got }) => assert_eq!(got, field),
        other => panic!("应为字段 {field} 的非法错误，实际 {other:?}"),
    }
}

#[test]
fn 空库无记录且非法查询键不命中() {
    let dir = TempDir::new("manual-empty");
    let db_path = dir.path().join("adaptive-wm.db");
    let store = SettingsStore::open(&db_path).expect("开空库");
    assert_eq!(store.get_manual_geometry("app-alpha-001"), None);
    assert_eq!(store.get_manual_geometry(""), None);
    assert_eq!(store.get_manual_geometry("  app-alpha-001  "), None);
    assert_eq!(store.get_manual_geometry(r"C:\Apps\notepad.exe"), None);
    assert!(store.list_manual_geometry().is_empty());
}

#[test]
fn 写入覆盖为最近一次且重启后逐字段命中() {
    let dir = TempDir::new("manual-restart");
    let db_path = dir.path().join("adaptive-wm.db");
    let latest = ManualGeometry {
        offset_x: -2560,
        offset_y: -40,
        width: 1024,
        height: 768,
        dpi: 144,
        monitor_key: "monitor-second-01".to_string(),
        ..sample("app-alpha-001")
    };
    {
        let mut store = SettingsStore::open(&db_path).expect("首次开库");
        store
            .put_manual_geometry(&sample("app-alpha-001"))
            .expect("写第一版几何");
        assert_eq!(
            store
                .put_manual_geometry(&latest)
                .expect("覆盖为最近一次几何"),
            latest
        );
        assert_eq!(
            store.get_manual_geometry("app-alpha-001"),
            Some(latest.clone())
        );
    }
    let reopened = SettingsStore::open(&db_path).expect("重启重开库");
    let hit = reopened
        .get_manual_geometry("app-alpha-001")
        .expect("重启后应命中应用 A 的最近几何");
    // 逐字段一致：偏移（负值/副屏）、尺寸、DPI 与目标屏引用都必须原样恢复。
    assert_eq!(hit.app_key, "app-alpha-001");
    assert_eq!(hit.offset_x, -2560);
    assert_eq!(hit.offset_y, -40);
    assert_eq!(hit.width, 1024);
    assert_eq!(hit.height, 768);
    assert_eq!(hit.dpi, 144);
    assert_eq!(hit.monitor_key, "monitor-second-01");
    // 应用 B 严格不命中 A 的记录（Fail-Closed，无默认几何）。
    assert_eq!(reopened.get_manual_geometry("app-beta-002"), None);
}

#[test]
fn 应用键精确匹配不做规范化折叠() {
    // 存储层禁止小写化/去空白折叠：大小写不同的键是两条不同记录，
    // 同名不同程序不会因键规范化在存储层碰撞——平台层须给出精确不透明键。
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let upper = sample("App-Alpha-001");
    store.put_manual_geometry(&upper).expect("写入原样键");
    assert_eq!(store.get_manual_geometry("app-alpha-001"), None);
    assert_eq!(store.get_manual_geometry("APP-ALPHA-001"), None);
    assert_eq!(store.get_manual_geometry(" App-Alpha-001"), None);
    assert_eq!(
        store.get_manual_geometry("App-Alpha-001"),
        Some(upper.clone())
    );
    let lower = sample("app-alpha-001");
    store.put_manual_geometry(&lower).expect("写入小写异键");
    assert_eq!(store.get_manual_geometry("App-Alpha-001"), Some(upper));
    assert_eq!(store.get_manual_geometry("app-alpha-001"), Some(lower));
    assert_eq!(store.list_manual_geometry().len(), 2);
}

#[test]
fn 非法应用键写入被拒且库与快照零污染() {
    let dir = TempDir::new("manual-bad-app-key");
    let db_path = dir.path().join("adaptive-wm.db");
    let mut store = SettingsStore::open(&db_path).expect("开库");
    let bad_keys = [
        String::new(),
        "   ".to_string(),
        " app-alpha-001".to_string(),
        "app-alpha-001 ".to_string(),
        "app alpha-001".to_string(),
        r"C:\Apps\notepad.exe".to_string(),
        "apps/notepad".to_string(),
        "notepad.exe".to_string(),
        "NOTEPAD.EXE".to_string(),
        r"app\bell".to_string(),
        "app#1".to_string(),
        "{12345678-1234-1234-1234-1234567890ab}".to_string(),
        "app-a\u{7}".to_string(),
        ".app-alpha-001".to_string(),
        "app-alpha-001.".to_string(),
        "C:app-alpha".to_string(),
        "应用-a".to_string(),
        "a".repeat(129),
    ];
    for key in &bad_keys {
        expect_field_err(
            store.put_manual_geometry(&sample(key)),
            "manual_geometry.app_key",
        );
        assert_eq!(
            store.get_manual_geometry(key),
            None,
            "非法键不应命中: {key:?}"
        );
    }
    assert!(store.list_manual_geometry().is_empty());
    drop(store);
    let reopened = SettingsStore::open(&db_path).expect("重开库确认零落盘");
    assert!(reopened.list_manual_geometry().is_empty());
}

#[test]
fn 非法几何与目标屏引用写入被拒且合法边界可写() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let mut cases: Vec<(ManualGeometry, &str)> = Vec::new();
    let mut case = |mut record: ManualGeometry, field: &'static str| {
        record.app_key = format!("app-bad-{}", cases.len());
        cases.push((record, field));
    };
    case(
        ManualGeometry {
            width: 0,
            ..sample("x")
        },
        "manual_geometry.width",
    );
    case(
        ManualGeometry {
            width: -5,
            ..sample("x")
        },
        "manual_geometry.width",
    );
    case(
        ManualGeometry {
            height: 0,
            ..sample("x")
        },
        "manual_geometry.height",
    );
    case(
        ManualGeometry {
            dpi: 0,
            ..sample("x")
        },
        "manual_geometry.dpi",
    );
    case(
        ManualGeometry {
            dpi: 47,
            ..sample("x")
        },
        "manual_geometry.dpi",
    );
    case(
        ManualGeometry {
            dpi: 961,
            ..sample("x")
        },
        "manual_geometry.dpi",
    );
    case(
        ManualGeometry {
            dpi: -96,
            ..sample("x")
        },
        "manual_geometry.dpi",
    );
    case(
        ManualGeometry {
            monitor_key: String::new(),
            ..sample("x")
        },
        "manual_geometry.monitor_key",
    );
    case(
        ManualGeometry {
            monitor_key: "   ".to_string(),
            ..sample("x")
        },
        "manual_geometry.monitor_key",
    );
    case(
        ManualGeometry {
            monitor_key: r"\\?\DISPLAY#SAC0001".to_string(),
            ..sample("x")
        },
        "manual_geometry.monitor_key",
    );
    case(
        ManualGeometry {
            monitor_key: "{12345678-1234-1234-1234-1234567890ab}".to_string(),
            ..sample("x")
        },
        "manual_geometry.monitor_key",
    );
    case(
        ManualGeometry {
            offset_x: i32::MAX - 10,
            width: 100,
            ..sample("x")
        },
        "manual_geometry.offset_x",
    );
    case(
        ManualGeometry {
            offset_y: i32::MAX - 10,
            height: 100,
            ..sample("x")
        },
        "manual_geometry.offset_y",
    );
    for (record, field) in &cases {
        expect_field_err(store.put_manual_geometry(record), field);
    }
    assert!(store.list_manual_geometry().is_empty());
    // 合法边界：DPI 两端、负偏移与终点恰贴 i32 上界都必须可写。
    store
        .put_manual_geometry(&ManualGeometry {
            dpi: 48,
            offset_x: i32::MIN + 1000,
            ..sample("edge-dpi-low")
        })
        .expect("DPI 下界应合法");
    store
        .put_manual_geometry(&ManualGeometry {
            dpi: 960,
            offset_x: i32::MAX - 100,
            width: 100,
            ..sample("edge-dpi-high")
        })
        .expect("DPI 上界与终点贴边应合法");
    // 冒号命名空间式不透明键（供数值 AppId 映射）与显示设备名裸样式的对照。
    store
        .put_manual_geometry(&ManualGeometry {
            monitor_key: "mon:9f27c1a4".to_string(),
            ..sample("app:12345")
        })
        .expect("命名空间式不透明键应合法");
    expect_field_err(
        store.put_manual_geometry(&ManualGeometry {
            monitor_key: "DISPLAY1".to_string(),
            ..sample("app-display-raw")
        }),
        "manual_geometry.monitor_key",
    );
    assert_eq!(store.list_manual_geometry().len(), 3);
}

#[test]
fn 损坏行逐条拒绝不崩溃且不影响有效记录() {
    let dir = TempDir::new("manual-corrupt-rows");
    let db_path = dir.path().join("adaptive-wm.db");
    let valid = sample("app-alpha-001");
    {
        let mut store = SettingsStore::open(&db_path).expect("开库写有效记录");
        store.put_manual_geometry(&valid).expect("写有效几何");
    }
    // 绕过校验直写坏行：读取层必须逐条拒绝，绝不整库打不开或拿坏行当默认。
    let raw = Connection::open(&db_path).expect("原始连接直写坏行");
    let bad_rows: &[(&str, i64, i64, i64, i64, i64, &str)] = &[
        ("bad-width-0", 0, 0, 0, 600, 96, "monitor-x"),
        ("bad-height-neg", 0, 0, 800, -1, 96, "monitor-x"),
        ("bad-dpi-zero", 0, 0, 800, 600, 0, "monitor-x"),
        ("bad-monitor-empty", 0, 0, 800, 600, 96, ""),
        (
            "bad-overflow",
            i64::from(i32::MAX),
            0,
            100,
            600,
            96,
            "monitor-x",
        ),
    ];
    for row in bad_rows {
        raw.execute(
            "INSERT INTO manual_geometry \
                (app_key, offset_x, offset_y, width, height, dpi, monitor_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![row.0, row.1, row.2, row.3, row.4, row.5, row.6],
        )
        .expect("直写坏行");
    }
    raw.execute(
        "INSERT INTO manual_geometry \
            (app_key, offset_x, offset_y, width, height, dpi, monitor_key) \
         VALUES ('bad-null-fields', 0, 0, NULL, 600, 96, NULL)",
        [],
    )
    .expect("直写缺字段行");
    raw.execute(
        "INSERT INTO manual_geometry \
            (app_key, offset_x, offset_y, width, height, dpi, monitor_key) \
         VALUES ('bad-text-width', 0, 0, 'abc', 600, 96, 'monitor-x')",
        [],
    )
    .expect("直写类型坏行");
    raw.execute(
        "INSERT INTO manual_geometry \
            (app_key, offset_x, offset_y, width, height, dpi, monitor_key) \
         VALUES (?1, 0, 0, 800, 600, 96, 'monitor-x')",
        params![r"C:\Apps\bad.exe"],
    )
    .expect("直写非法键坏行");
    drop(raw);
    let reopened = SettingsStore::open(&db_path).expect("坏行不阻断开库预加载");
    assert_eq!(
        reopened.get_manual_geometry("app-alpha-001"),
        Some(valid.clone())
    );
    for key in [
        "bad-width-0",
        "bad-height-neg",
        "bad-dpi-zero",
        "bad-monitor-empty",
        "bad-overflow",
        "bad-null-fields",
        "bad-text-width",
        r"C:\Apps\bad.exe",
    ] {
        assert_eq!(
            reopened.get_manual_geometry(key),
            None,
            "坏行不应命中: {key}"
        );
    }
    assert_eq!(reopened.list_manual_geometry(), vec![valid]);
}

#[test]
fn 非法utf8手动几何跳过且保留前后有效记录() {
    let dir = TempDir::new("manual-invalid-utf8");
    let db_path = dir.path().join("adaptive-wm.db");
    let before = sample("app-a");
    let after = sample("app-z");
    {
        let mut store = SettingsStore::open(&db_path).expect("开库");
        store
            .put_manual_geometry(&before)
            .expect("写前一条有效记录");
        store.put_manual_geometry(&after).expect("写后一条有效记录");
    }
    Connection::open(&db_path)
        .expect("打开合成库")
        .execute_batch(
            "INSERT INTO manual_geometry VALUES
                ('app-m',0,0,800,600,96,CAST(x'80' AS TEXT)),
                ('app-n',0,0,CAST(x'80' AS TEXT),600,96,'monitor-x');",
        )
        .expect("写入含非法 UTF-8 的文本列与数值列");
    let reopened = SettingsStore::open(&db_path).expect("坏行不阻断重开");
    assert_eq!(reopened.list_manual_geometry(), vec![before, after]);
}
