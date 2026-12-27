//! 旧来源有内容但暂时读不全时，不把这一轮结果当成成功导入。
mod common;

use common::{create_legacy_profiles_db, TempDir};
use std::fs;
use wm_store::{
    AppSettings, HotkeyAction, ImportStatus, ImportWarningCode, MotionLevel, SettingsStore,
};

#[test]
fn bom_settings_import_like_plain_utf8_including_private_apps() {
    let input = br#"{"local_only_apps":["private.exe"],"motion_style":"off","hotkeys":{"fit":"Ctrl+Alt+G"}}"#;

    let bytes = [b"\xEF\xBB\xBF".as_slice(), input.as_slice()].concat();
    let root = TempDir::new("settings-bom");
    let import = |data: &[u8]| {
        fs::write(root.path().join("settings.json"), data).unwrap();
        let mut store = SettingsStore::open_in_memory().unwrap();
        let report = store.import_legacy_if_needed(root.path()).unwrap();
        (store, report)
    };
    let (expected, _) = import(input);
    let (actual, report) = import(&bytes);
    assert_eq!(report.settings_json.status, ImportStatus::Imported);
    assert!(actual
        .get_local_only_apps()
        .unwrap()
        .iter()
        .any(|app| app == "private.exe"));
    assert_eq!(
        actual.get_settings().unwrap(),
        expected.get_settings().unwrap()
    );
    assert_eq!(
        actual.get_hotkey_bindings().unwrap(),
        expected.get_hotkey_bindings().unwrap()
    );
    assert_eq!(fs::read(root.path().join("settings.json")).unwrap(), bytes);
}

#[test]
fn busy_profiles_retry_after_unlock_without_reimporting_settings() {
    let root = TempDir::new("legacy-locked");
    let path = root.path().join("profiles.db");
    create_legacy_profiles_db(&path, &[], &[]).unwrap();
    fs::write(root.path().join("settings.json"), b"{}").unwrap();
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch(
        "INSERT INTO profiles VALUES ('code.exe','Main','',2560,1440,120,'auto',1280,860,'keep',1.0,10.0);
         BEGIN EXCLUSIVE;",
    ).unwrap();
    let mut store = SettingsStore::open_in_memory().unwrap();
    let first = store.import_legacy_if_needed(root.path()).unwrap();
    assert_eq!(first.settings_json.status, ImportStatus::Imported);
    assert_eq!(first.profiles_db.status, ImportStatus::Deferred);
    assert_eq!(
        first.profiles_db.warnings[0].code,
        ImportWarningCode::SourceUnavailable
    );
    assert_eq!(first.profiles_db.imported_count, 0);
    assert!(store.list_imported_profiles().unwrap().is_empty());
    writer.execute_batch("ROLLBACK").unwrap();
    let second = store.import_legacy_if_needed(root.path()).unwrap();
    assert_eq!(second.settings_json.status, ImportStatus::AlreadyDone);
    assert!(second.settings_json.warnings.is_empty());
    assert_eq!(second.profiles_db.status, ImportStatus::Imported);
    assert_eq!(second.profiles_db.imported_count, 1);
    assert_eq!(store.list_imported_profiles().unwrap().len(), 1);
    assert_eq!(
        store
            .import_legacy_if_needed(root.path())
            .unwrap()
            .profiles_db
            .status,
        ImportStatus::AlreadyDone
    );
}

#[test]
fn deferred_settings_preserve_new_choices_and_merge_privacy() {
    let root = TempDir::new("legacy-settings-retry");
    let path = root.path().join("settings.json");
    // 同名目录使首次读取失败，两种平台都不依赖文件权限和当前用户身份。
    fs::create_dir(&path).unwrap();
    let mut store = SettingsStore::open_in_memory().unwrap();
    store.set_local_only_apps(&["current.exe".into()]).unwrap();
    let first = store.import_legacy_if_needed(root.path()).unwrap();
    assert_eq!(first.settings_json.status, ImportStatus::Deferred);
    assert_eq!(
        first.settings_json.warnings[0].code,
        ImportWarningCode::SourceUnavailable
    );
    assert!(store.get_local_only_apps().is_err());
    assert!(store.set_local_only_apps(&[]).is_err());
    let settings = AppSettings {
        motion_level: MotionLevel::Reduced,
        ..AppSettings::default()
    };
    store.set_settings(settings).unwrap();
    let mut edited = store.get_hotkey_bindings().unwrap();
    edited.insert(HotkeyAction::Fit, None);
    store.set_hotkey_bindings(&edited).unwrap();
    fs::remove_dir(&path).unwrap();
    fs::write(
        &path,
        br#"{"local_only_apps":["legacy.exe"],"motion_style":"off"}"#,
    )
    .unwrap();
    let second = store.import_legacy_if_needed(root.path()).unwrap();
    assert_eq!(second.settings_json.status, ImportStatus::Imported);
    assert_eq!(second.settings_json.imported_count, 0);
    assert_eq!(store.get_settings().unwrap(), settings);
    assert_eq!(store.get_hotkey_bindings().unwrap(), edited);
    let apps = store.get_local_only_apps().unwrap();
    for name in ["legacy.exe", "current.exe"] {
        assert!(apps.iter().any(|app| app == name));
    }
}

#[test]
fn explicitly_saved_defaults_survive_a_late_import_after_restart() {
    let root = TempDir::new("legacy-explicit-defaults");
    let db = root.path().join("new.db");
    let mut store = SettingsStore::open(&db).unwrap();
    let defaults = store.get_hotkey_bindings().unwrap();
    store.set_hotkey_bindings(&defaults).unwrap();
    store.set_settings(AppSettings::default()).unwrap();
    drop(store);
    fs::write(
        root.path().join("settings.json"),
        br#"{"motion_style":"off","hotkeys":{"fit":"Ctrl+Alt+G"}}"#,
    )
    .unwrap();
    let mut reopened = SettingsStore::open(&db).unwrap();
    let report = reopened.import_legacy_if_needed(root.path()).unwrap();
    assert_eq!(report.settings_json.status, ImportStatus::Imported);
    assert_eq!(reopened.get_settings().unwrap(), AppSettings::default());
    assert_eq!(reopened.get_hotkey_bindings().unwrap(), defaults);
}

#[test]
fn missing_column_does_not_mask_a_healthy_table() {
    let root = TempDir::new("legacy-no-column");
    let path = root.path().join("profiles.db");
    let fixture = common::load_legacy_fixture();
    create_legacy_profiles_db(&path, &[], fixture["envelopes"].as_array().unwrap()).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE profiles RENAME COLUMN score TO old_score")
        .unwrap();
    let mut store = SettingsStore::open_in_memory().unwrap();
    let result = store
        .import_legacy_if_needed(root.path())
        .unwrap()
        .profiles_db;
    assert_eq!(result.status, ImportStatus::Imported);
    assert_eq!(
        result.warnings[0].code,
        ImportWarningCode::ProfilesTableUnavailable
    );
    assert_eq!(store.list_imported_envelopes().unwrap().len(), 1);
    let retry = store
        .import_legacy_if_needed(root.path())
        .unwrap()
        .profiles_db;
    assert_eq!(retry.status, ImportStatus::AlreadyDone);
    assert!(retry.warnings.is_empty());
}
