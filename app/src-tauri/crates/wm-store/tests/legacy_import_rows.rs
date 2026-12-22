//! 旧 `profiles.db` 导入的行级降级：坏行跳过、缺表按可用表导入、重复行不虚增计数。

mod common;

use std::fs;
use std::path::Path;

use rusqlite::{params, Connection};
use wm_store::{ImportStatus, SettingsStore};

use common::TempDir;

#[test]
fn 旧库坏行跳过并按行警告() {
    let root = TempDir::new("legacy-bad-rows");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    let db_path = legacy_dir.join("profiles.db");
    {
        let conn = Connection::open(&db_path).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE profiles (process_name TEXT, class_name TEXT, title_rule TEXT, \
                res_w INTEGER, res_h INTEGER, dpi INTEGER, source TEXT, width INTEGER, \
                height INTEGER, anchor TEXT, score REAL, updated_at REAL); \
             CREATE TABLE envelopes (app_id TEXT PRIMARY KEY, tiers_json TEXT, \
                height_rule TEXT, source TEXT, min_width INTEGER, min_height INTEGER, \
                saturation_width INTEGER, aspect_ratio REAL, dpi INTEGER, updated_at REAL);",
        )
        .expect("建旧表");
        conn.execute(
            "INSERT INTO profiles VALUES ('code.exe','Main','',2560,1440,120,'auto',1280,860,'keep',1.0,10.0)",
            [],
        )
        .expect("写合法行");
        conn.execute(
            "INSERT INTO profiles VALUES ('bad.exe','Main','',2560,1440,120,'auto','宽',860,'bogus',1.0,10.0)",
            [],
        )
        .expect("写坏行（宽非数值且锚点非法）");
        conn.execute(
            "INSERT INTO envelopes VALUES ('code.exe','{不是JSON','aspect','measured',400,300,NULL,NULL,120,10.0)",
            [],
        )
        .expect("写坏包络行");
    }
    let mut store = SettingsStore::open(&root.path().join("adaptive-wm.db")).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("含坏行的导入");
    assert_eq!(report.profiles_db.status, ImportStatus::Imported);
    assert_eq!(report.profiles_db.imported_count, 1);
    let codes: Vec<&str> = report
        .profiles_db
        .warnings
        .iter()
        .map(|w| w.code.as_str())
        .collect();
    assert_eq!(codes, vec!["invalid_profile_row", "invalid_envelope_row"]);
    assert_eq!(store.list_imported_profiles().expect("导入配置").len(), 1);
    assert_eq!(store.list_imported_envelopes().expect("导入包络").len(), 0);
}

#[test]
fn 旧库缺表时按可用表导入且全缺回退() {
    // 缺 envelopes 表：profiles 仍导入，记一条整表警告。
    let root = TempDir::new("legacy-missing-table");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    {
        let conn = Connection::open(legacy_dir.join("profiles.db")).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE profiles (process_name TEXT, class_name TEXT, title_rule TEXT, \
                res_w INTEGER, res_h INTEGER, dpi INTEGER, source TEXT, width INTEGER, \
                height INTEGER, anchor TEXT, score REAL, updated_at REAL); \
             INSERT INTO profiles VALUES ('code.exe','Main','',2560,1440,120,'manual',1280,860,'left',NULL,10.0);",
        )
        .expect("只建 profiles 表并写一行");
    }
    let mut store = SettingsStore::open(&root.path().join("adaptive-wm.db")).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("缺表导入");
    assert_eq!(report.profiles_db.status, ImportStatus::Imported);
    assert_eq!(report.profiles_db.imported_count, 1);
    assert_eq!(report.profiles_db.warnings.len(), 1);
    assert_eq!(
        report.profiles_db.warnings[0].code.as_str(),
        "envelopes_table_unavailable"
    );

    // 完全不是数据库的垃圾文件：两表皆不可用，走 corrupted_fallback 且不崩。
    let root2 = TempDir::new("legacy-garbage-db");
    let legacy_dir2 = root2.path().join("legacy");
    fs::create_dir_all(&legacy_dir2).expect("建旧版目录");
    fs::write(legacy_dir2.join("profiles.db"), b"not a database at all").expect("写垃圾文件");
    let mut store2 = SettingsStore::open(&root2.path().join("adaptive-wm.db")).expect("开新库");
    let report2 = store2
        .import_legacy_if_needed(&legacy_dir2)
        .expect("垃圾库导入不崩");
    assert_eq!(report2.profiles_db.status, ImportStatus::CorruptedFallback);
    assert_eq!(report2.profiles_db.warnings.len(), 2);
    assert!(Path::new(&legacy_dir2.join("profiles.db")).exists());
    // 垃圾文件未被改动。
    assert_eq!(
        fs::read(legacy_dir2.join("profiles.db")).expect("复读垃圾文件"),
        b"not a database at all"
    );
}

#[test]
fn 插入重复行时_or_ignore_计数不虚增() {
    // 同一张旧表里出现复合主键重复行（理论上旧库主键约束挡住，
    // 这里用无主键的旧表手工复现）时应只计一次真实插入。
    let root = TempDir::new("legacy-duplicate-rows");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    {
        let conn = Connection::open(legacy_dir.join("profiles.db")).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE profiles (process_name TEXT, class_name TEXT, title_rule TEXT, \
                res_w INTEGER, res_h INTEGER, dpi INTEGER, source TEXT, width INTEGER, \
                height INTEGER, anchor TEXT, score REAL, updated_at REAL); \
             CREATE TABLE envelopes (app_id TEXT PRIMARY KEY, tiers_json TEXT, \
                height_rule TEXT, source TEXT, min_width INTEGER, min_height INTEGER, \
                saturation_width INTEGER, aspect_ratio REAL, dpi INTEGER, updated_at REAL);",
        )
        .expect("建旧表");
        for _ in 0..2 {
            conn.execute(
                "INSERT INTO profiles VALUES ('code.exe','Main','',2560,1440,120,'auto',1280,860,'keep',1.0,10.0)",
                params![],
            )
            .expect("写重复合法行");
        }
    }
    let mut store = SettingsStore::open(&root.path().join("adaptive-wm.db")).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("重复行导入");
    assert_eq!(report.profiles_db.imported_count, 1);
    assert_eq!(store.list_imported_profiles().expect("导入配置").len(), 1);
}

#[test]
fn score为非有限值时安全处理() {
    // 安全处理口径：±Inf 小于有限数语义、读回时整行拒收（finite 校验）；
    // NaN 经 SQLite 写库即转为 NULL（SQLite 存储层约定），故读回为无 score
    // 的合法行而非坏行——两种结果都必须确定、不 panic、不落非有限数。
    let root = TempDir::new("legacy-nonfinite-score");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    {
        let conn = Connection::open(legacy_dir.join("profiles.db")).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE profiles (process_name TEXT, class_name TEXT, title_rule TEXT, \
                res_w INTEGER, res_h INTEGER, dpi INTEGER, source TEXT, width INTEGER, \
                height INTEGER, anchor TEXT, score REAL, updated_at REAL); \
             CREATE TABLE envelopes (app_id TEXT PRIMARY KEY, tiers_json TEXT, \
                height_rule TEXT, source TEXT, min_width INTEGER, min_height INTEGER, \
                saturation_width INTEGER, aspect_ratio REAL, dpi INTEGER, updated_at REAL);",
        )
        .expect("建旧表");
        for (name, score) in [
            ("ok.exe", 1.5_f64),
            ("pos-inf.exe", f64::INFINITY),
            ("neg-inf.exe", f64::NEG_INFINITY),
            ("nan.exe", f64::NAN),
        ] {
            conn.execute(
                "INSERT INTO profiles VALUES (?1,'Main','',2560,1440,120,'auto',1280,860,'keep',?2,10.0)",
                params![name, score],
            )
            .expect("写 score 测试行");
        }
    }
    let mut store = SettingsStore::open(&root.path().join("adaptive-wm.db")).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("非有限 score 导入不崩");
    assert_eq!(report.profiles_db.status, ImportStatus::Imported);
    // 有限行与 NaN 转 NULL 的行导入（2 行），±Inf 两行被跳过并各记一条警告。
    assert_eq!(report.profiles_db.imported_count, 2);
    let codes: Vec<&str> = report
        .profiles_db
        .warnings
        .iter()
        .map(|w| w.code.as_str())
        .collect();
    assert_eq!(codes, vec!["invalid_profile_row", "invalid_profile_row"]);
    let profiles = store.list_imported_profiles().expect("导入配置");
    let names: Vec<&str> = profiles.iter().map(|p| p.process_name.as_str()).collect();
    assert_eq!(names, vec!["nan.exe", "ok.exe"]);
    for profile in &profiles {
        assert!(
            profile.score.is_none_or(|s| s.is_finite()),
            "落库 score 必须有限或缺失: {}",
            profile.process_name
        );
    }
    assert_eq!(
        profiles
            .iter()
            .find(|p| p.process_name == "nan.exe")
            .expect("NaN 行已导入")
            .score,
        None
    );
    assert_eq!(
        profiles
            .iter()
            .find(|p| p.process_name == "ok.exe")
            .expect("有限行已导入")
            .score,
        Some(1.5)
    );
}

fn import_invalid_utf8(bad_insert: &str, warning_code: &str) {
    let root = TempDir::new("legacy-invalid-utf8");
    let path = root.path().join("profiles.db");
    {
        let conn = Connection::open(&path).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE profiles (process_name TEXT, class_name TEXT, title_rule TEXT,
                res_w INTEGER, res_h INTEGER, dpi INTEGER, source TEXT, width INTEGER,
                height INTEGER, anchor TEXT, score REAL, updated_at REAL);
             CREATE TABLE envelopes (app_id TEXT PRIMARY KEY, tiers_json TEXT,
                height_rule TEXT, source TEXT, min_width INTEGER, min_height INTEGER,
                saturation_width INTEGER, aspect_ratio REAL, dpi INTEGER, updated_at REAL);
             INSERT INTO profiles VALUES
                ('a.exe','主窗口','',2560,1440,120,'auto',1280,860,'keep',1.0,10.0),
                ('z.exe','编辑器','',2560,1440,120,'manual',1024,768,'left',NULL,11.0);
             INSERT INTO envelopes VALUES
                ('a.exe','[]','aspect','measured',400,300,NULL,NULL,120,10.0),
                ('z.exe','[]','free','preset',500,350,NULL,NULL,144,11.0);",
        )
        .expect("写正常邻行");
        conn.execute_batch(bad_insert).expect("写非法 UTF-8 行");
    }

    let mut store = SettingsStore::open_in_memory().expect("开新库");
    let report = store
        .import_legacy_if_needed(root.path())
        .expect("坏行不阻断导入")
        .profiles_db;
    assert_eq!(report.status, ImportStatus::Imported);
    assert_eq!(report.imported_count, 4);
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].code.as_str(), warning_code);
    let profiles = store.list_imported_profiles().expect("读回配置");
    let envelopes = store.list_imported_envelopes().expect("读回包络");
    assert_eq!(profiles.len(), 2);
    assert_eq!(envelopes.len(), 2);
    assert_eq!(
        (
            &*profiles[0].process_name,
            &*profiles[0].class_name,
            profiles[0].width
        ),
        ("a.exe", "主窗口", 1280)
    );
    assert_eq!(
        (
            &*profiles[1].process_name,
            &*profiles[1].class_name,
            profiles[1].width
        ),
        ("z.exe", "编辑器", 1024)
    );
    assert_eq!(
        (
            &*envelopes[0].app_id,
            &*envelopes[0].tiers_json,
            envelopes[0].dpi
        ),
        ("a.exe", "[]", 120)
    );
    assert_eq!(
        (
            &*envelopes[1].app_id,
            &*envelopes[1].tiers_json,
            envelopes[1].dpi
        ),
        ("z.exe", "[]", 144)
    );
}

#[test]
fn 非法utf8旧配置记警告且保留正常邻行() {
    import_invalid_utf8(
        "INSERT INTO profiles VALUES
            ('m.exe',CAST(x'80' AS TEXT),'',2560,1440,120,'auto',1280,860,'keep',1.0,10.0);",
        "invalid_profile_row",
    );
}

#[test]
fn 非法utf8旧包络记警告且保留正常邻行() {
    import_invalid_utf8(
        "INSERT INTO envelopes VALUES
            ('m.exe',CAST(x'80' AS TEXT),'aspect','measured',400,300,NULL,NULL,120,10.0);",
        "invalid_envelope_row",
    );
}
