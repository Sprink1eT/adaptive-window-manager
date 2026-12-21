//! 旧版只读导入对拍：逐场景核对设置/热键/隐私与两表行，
//! 并断言旧文件逐字节不变、目录无新增文件、二次导入幂等。

mod common;

use std::fs;

use serde_json::Value;
use wm_store::{
    default_stored_table, AppSettings, AutoFitOnboarding, HotkeyAction, ImportStatus,
    LegacyImportReport, MotionLevel, SettingsStore, WindowBackground,
};

use common::{create_legacy_profiles_db, dir_entries, load_legacy_fixture, TempDir};

fn expected_status(text: &str) -> ImportStatus {
    match text {
        "imported" => ImportStatus::Imported,
        "corrupted_fallback" => ImportStatus::CorruptedFallback,
        other => panic!("样例里出现未预期状态: {other}"),
    }
}

fn assert_settings_case(case: &Value, fixture: &Value) {
    let root = TempDir::new("legacy-case");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    fs::write(
        legacy_dir.join("settings.json"),
        case["settings_json_text"].as_str().expect("场景文本"),
    )
    .expect("写旧 settings.json");
    let profiles = fixture["profiles"].as_array().expect("样例 profiles");
    let envelopes = fixture["envelopes"].as_array().expect("样例 envelopes");
    create_legacy_profiles_db(&legacy_dir.join("profiles.db"), profiles, envelopes)
        .expect("动态生成旧 profiles.db");
    let settings_bytes_before = fs::read(legacy_dir.join("settings.json")).expect("读旧设置");
    let profiles_bytes_before = fs::read(legacy_dir.join("profiles.db")).expect("读旧库");
    let entries_before = dir_entries(&legacy_dir);

    let db_path = root.path().join("new").join("adaptive-wm.db");
    let mut store = SettingsStore::open(&db_path).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("执行旧版导入");
    let expected = &case["expected_import"];

    // 报告（状态/计数/警告）与样例逐字段一致。
    assert_eq!(
        report.settings_json.status,
        expected_status(expected["status"].as_str().expect("期望状态"))
    );
    let bound = expected["hotkey_bindings"]
        .as_object()
        .expect("期望绑定表")
        .values()
        .filter(|v| !v.is_null())
        .count();
    let expected_count = if expected["status"] == "imported" {
        bound
    } else {
        0
    };
    assert_eq!(report.settings_json.imported_count, expected_count);
    let actual_warnings: Vec<(Option<String>, &'static str)> = report
        .settings_json
        .warnings
        .iter()
        .map(|w| (w.action.map(|a| a.as_str().to_string()), w.code.as_str()))
        .collect();
    let expected_warnings: Vec<(Option<String>, String)> = expected["warnings"]
        .as_array()
        .expect("期望警告")
        .iter()
        .map(|w| {
            (
                w["action"].as_str().map(ToString::to_string),
                w["code"].as_str().expect("警告码").to_string(),
            )
        })
        .collect();
    assert_eq!(actual_warnings.len(), expected_warnings.len());
    for (actual, expect) in actual_warnings.iter().zip(&expected_warnings) {
        assert_eq!(actual.0, expect.0);
        assert_eq!(actual.1, expect.1);
    }

    // 落库后的设置/热键/隐私与样例期望一致（损坏场景即默认）。
    let settings = store.get_settings().expect("读导入后设置");
    assert_eq!(settings.window_background.as_str(), "mica");
    assert_eq!(
        settings.motion_level.as_str(),
        expected["motion_level"].as_str().expect("期望动效")
    );
    assert_eq!(
        settings.window_background.as_str(),
        expected["window_background"].as_str().expect("期望背景")
    );
    let table = store.get_hotkey_bindings().expect("读导入后热键表");
    assert_eq!(table.len(), 10);
    for (action_text, chord_text) in expected["hotkey_bindings"].as_object().unwrap() {
        let action = wm_store::HotkeyAction::from_str(action_text).expect("样例动作名");
        let actual = table
            .get(&action)
            .and_then(|c| *c)
            .map(|c| c.to_config_string());
        assert_eq!(
            actual.as_deref(),
            chord_text.as_str(),
            "动作 {action_text} 的导入绑定漂移"
        );
    }
    let expected_apps: Vec<String> = expected["local_only_apps"]
        .as_array()
        .expect("期望隐私名单")
        .iter()
        .map(|v| v.as_str().expect("应用名").to_string())
        .collect();
    assert_eq!(
        store.get_local_only_apps().expect("读导入后隐私名单"),
        expected_apps
    );

    // profiles.db 与 settings 状态无关、独立导入（损坏场景同样导入成功）。
    assert_eq!(report.profiles_db.status, ImportStatus::Imported);
    assert_eq!(
        report.profiles_db.imported_count,
        profiles.len() + envelopes.len()
    );
    let imported_profiles = store.list_imported_profiles().expect("列导入配置");
    assert_eq!(imported_profiles.len(), profiles.len());
    for (actual, row) in imported_profiles.iter().zip(profiles) {
        assert_eq!(
            actual.process_name,
            row["process_name"].as_str().expect("进程名")
        );
        assert_eq!(actual.class_name, row["class_name"].as_str().expect("类名"));
        let rule = row["title_rule"].as_str().expect("标题规则");
        assert_eq!(
            actual.title_rule.as_deref(),
            if rule.is_empty() { None } else { Some(rule) }
        );
        assert_eq!(actual.res_w, row["res_w"].as_i64().expect("res_w") as i32);
        assert_eq!(actual.res_h, row["res_h"].as_i64().expect("res_h") as i32);
        assert_eq!(actual.dpi, row["dpi"].as_i64().expect("dpi") as i32);
        assert_eq!(actual.source, row["source"].as_str().expect("来源"));
        assert_eq!(actual.width, row["width"].as_i64().expect("宽") as i32);
        assert_eq!(actual.height, row["height"].as_i64().expect("高") as i32);
        assert_eq!(actual.anchor, row["anchor"].as_str().expect("锚点"));
        assert_eq!(
            actual.score,
            row["score"].as_f64(),
            "score 应原样保留（含 NULL）"
        );
        assert_eq!(
            actual.updated_at,
            row["updated_at"].as_f64().expect("更新时间")
        );
    }
    let imported_envelopes = store.list_imported_envelopes().expect("列导入包络");
    assert_eq!(imported_envelopes.len(), envelopes.len());
    for (actual, row) in imported_envelopes.iter().zip(envelopes) {
        assert_eq!(actual.app_id, row["app_id"].as_str().expect("app_id"));
        assert_eq!(
            actual.tiers_json,
            row["tiers_json"].as_str().expect("tiers_json"),
            "包络文本应原样导入"
        );
        assert_eq!(
            actual.height_rule,
            row["height_rule"].as_str().expect("高度规则")
        );
        assert_eq!(actual.source, row["source"].as_str().expect("包络来源"));
        assert_eq!(
            actual.min_width,
            row["min_width"].as_i64().expect("最小宽") as i32
        );
        assert_eq!(
            actual.min_height,
            row["min_height"].as_i64().expect("最小高") as i32
        );
        assert_eq!(
            actual.saturation_width,
            row["saturation_width"].as_i64().map(|v| v as i32)
        );
        assert_eq!(actual.aspect_ratio, row["aspect_ratio"].as_f64());
        assert_eq!(actual.dpi, row["dpi"].as_i64().expect("包络 dpi") as i32);
        assert_eq!(
            actual.updated_at,
            row["updated_at"].as_f64().expect("包络更新时间")
        );
    }

    // 只读承诺：导入后旧文件逐字节不变，目录条目不新增（不生成 -wal/-shm）。
    assert_eq!(
        fs::read(legacy_dir.join("settings.json")).expect("复读旧设置"),
        settings_bytes_before
    );
    assert_eq!(
        fs::read(legacy_dir.join("profiles.db")).expect("复读旧库"),
        profiles_bytes_before
    );
    assert_eq!(dir_entries(&legacy_dir), entries_before);
}

#[test]
fn 五个共享场景逐字段对拍() {
    let fixture = load_legacy_fixture();
    let cases = fixture["settings_cases"].as_array().expect("场景清单");
    assert_eq!(cases.len(), 5, "样例场景数漂移（防截断）");
    assert_eq!(fixture["profiles"].as_array().expect("profiles").len(), 2);
    assert_eq!(fixture["envelopes"].as_array().expect("envelopes").len(), 1);
    for case in cases {
        assert_settings_case(case, &fixture);
    }
}

#[test]
fn 二次导入幂等且不覆盖已改的新版设置() {
    let root = TempDir::new("legacy-idempotent");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    fs::write(
        legacy_dir.join("settings.json"),
        r#"{"motion_style":"off","hotkey_migration_notice":false,"hotkeys":{"fit":"Ctrl+Alt+G"}}"#,
    )
    .expect("写旧设置");
    create_legacy_profiles_db(&legacy_dir.join("profiles.db"), &[], &[]).expect("建空旧库");

    let db_path = root.path().join("adaptive-wm.db");
    let mut store = SettingsStore::open(&db_path).expect("开新库");
    let first = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("首次导入");
    assert_eq!(first.settings_json.status, ImportStatus::Imported);
    assert_eq!(first.profiles_db.status, ImportStatus::Imported);

    let changed = AppSettings {
        window_background: WindowBackground::Solid,
        motion_level: MotionLevel::Reduced,
        auto_fit_onboarding: AutoFitOnboarding::Enabled,
    };
    store.set_settings(changed).expect("改新版设置");

    let second = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("二次导入");
    assert_eq!(second.settings_json.status, ImportStatus::AlreadyDone);
    assert_eq!(second.profiles_db.status, ImportStatus::AlreadyDone);
    assert_eq!(
        store.get_settings().expect("幂等后读设置"),
        changed,
        "二次导入不得覆盖用户的新版设置"
    );
}

#[test]
fn 来源缺失返回_not_found_且之后出现仍可导入() {
    let root = TempDir::new("legacy-missing");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建空旧版目录");
    let db_path = root.path().join("adaptive-wm.db");
    let mut store = SettingsStore::open(&db_path).expect("开新库");
    let missing = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("空目录导入");
    assert_eq!(missing.settings_json.status, ImportStatus::NotFound);
    assert_eq!(missing.profiles_db.status, ImportStatus::NotFound);

    fs::write(
        legacy_dir.join("settings.json"),
        r#"{"motion_style":"grid","hotkey_migration_notice":false}"#,
    )
    .expect("后写旧设置");
    create_legacy_profiles_db(&legacy_dir.join("profiles.db"), &[], &[]).expect("后建旧库");
    let later = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("旧文件出现后导入");
    assert_eq!(later.settings_json.status, ImportStatus::Imported);
    assert_eq!(later.profiles_db.status, ImportStatus::Imported);
}

/// 以给定字节内容当作旧 `settings.json` 在全新新库上导入一次，
/// 返回临时目录（须保持存活到断言结束）、新库与报告。
fn import_settings_bytes(bytes: &[u8]) -> (TempDir, SettingsStore, LegacyImportReport) {
    let root = TempDir::new("legacy-settings-boundary");
    let legacy_dir = root.path().join("legacy");
    fs::create_dir_all(&legacy_dir).expect("建旧版目录");
    fs::write(legacy_dir.join("settings.json"), bytes).expect("写旧 settings.json 字节");
    let mut store = SettingsStore::open(&root.path().join("adaptive-wm.db")).expect("开新库");
    let report = store
        .import_legacy_if_needed(&legacy_dir)
        .expect("边界导入不崩");
    (root, store, report)
}

#[test]
fn 设置文件边界_非utf8与顶层数组回退且hotkeys为空按默认() {
    // 非 UTF-8 字节：解析层直接失败，走 corrupted_fallback 且保留默认设置。
    let (_root_a, store_a, report_a) = import_settings_bytes(&[0x7b, 0xff, 0xfe, 0x7d]);
    assert_eq!(
        report_a.settings_json.status,
        ImportStatus::CorruptedFallback
    );
    assert_eq!(report_a.settings_json.warnings.len(), 1);
    assert_eq!(
        report_a.settings_json.warnings[0].code.as_str(),
        "corrupted_json"
    );
    assert_eq!(
        store_a.get_settings().expect("读回退后设置"),
        AppSettings::default()
    );

    // 顶层是 JSON 数组而非对象：同样回退，不尝试逐字段解读。
    let (_root_b, store_b, report_b) = import_settings_bytes(b"[1,2,3]");
    assert_eq!(
        report_b.settings_json.status,
        ImportStatus::CorruptedFallback
    );
    assert_eq!(
        report_b.settings_json.warnings[0].code.as_str(),
        "corrupted_json"
    );
    assert_eq!(
        store_b.get_settings().expect("读回退后设置"),
        AppSettings::default()
    );

    // hotkeys 为 null：与缺失同义，整表按默认键导入且无警告。
    let (_root_c, store_c, report_c) = import_settings_bytes(
        br#"{"motion_style":"off","hotkey_migration_notice":false,"hotkeys":null}"#,
    );
    assert_eq!(report_c.settings_json.status, ImportStatus::Imported);
    assert!(report_c.settings_json.warnings.is_empty());
    assert_eq!(
        store_c.get_hotkey_bindings().expect("读默认表"),
        default_stored_table()
    );
    assert_eq!(
        store_c.get_settings().expect("读动效").motion_level,
        MotionLevel::Off
    );
}

#[test]
fn 默认键被先到动作占用时冲突动作回退为解绑() {
    // save 的候选键不合法（仅 Shift）要回退默认键，但默认键已被 fit 先占：
    // 按任务书规则回退失败即置 None，落库表仍零冲突。
    let (_root_a, mut store, report) = import_settings_bytes(
        br#"{"hotkey_migration_notice":false,"hotkeys":{"fit":"Ctrl+Alt+S","save":"Shift+S"}}"#,
    );
    assert_eq!(report.settings_json.status, ImportStatus::Imported);
    let warnings: Vec<(Option<&str>, &str)> = report
        .settings_json
        .warnings
        .iter()
        .map(|w| (w.action.map(|a| a.as_str()), w.code.as_str()))
        .collect();
    assert_eq!(warnings, vec![(Some("save"), "not_persistent_hotkey")]);
    let table = store.get_hotkey_bindings().expect("读导入热键表");
    assert_eq!(
        table
            .get(&HotkeyAction::Fit)
            .and_then(|c| *c)
            .map(|c| c.to_config_string())
            .as_deref(),
        Some("Ctrl+Alt+S")
    );
    assert_eq!(table.get(&HotkeyAction::Save), Some(&None));
    // 零冲突不变量：整表能通过存储层校验直接写回。
    store
        .set_hotkey_bindings(&table)
        .expect("导入表应零冲突可写回");

    // 变体：save 缺失（顶默认键）但默认键同样被 fit 占用 → None 并警告重复。
    let (_root_b, store_b, report_b) = import_settings_bytes(
        br#"{"hotkey_migration_notice":false,"hotkeys":{"fit":"Ctrl+Alt+S"}}"#,
    );
    assert_eq!(report_b.settings_json.status, ImportStatus::Imported);
    let warnings_b: Vec<(Option<&str>, &str)> = report_b
        .settings_json
        .warnings
        .iter()
        .map(|w| (w.action.map(|a| a.as_str()), w.code.as_str()))
        .collect();
    assert_eq!(warnings_b, vec![(Some("save"), "duplicate_hotkey")]);
    assert_eq!(
        store_b
            .get_hotkey_bindings()
            .expect("读导入热键表")
            .get(&HotkeyAction::Save),
        Some(&None)
    );
}
