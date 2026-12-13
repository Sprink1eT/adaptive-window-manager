//! 存储 API 行为测试：默认值、往返、解绑持久化、热键拒绝零改动、隐私强制保留、版本守卫。

mod common;

use std::path::Path;

use rusqlite::Connection;
use wm_core::hotkey::HotkeyCombo;
use wm_store::{
    default_db_path, default_stored_table, legacy_dir, legacy_profiles_db_path,
    legacy_settings_path, AppSettings, HotkeyAction, MotionLevel, SettingsStore, StoreError,
    StoredHotkeyTable, WindowBackground,
};

use common::TempDir;

fn combo(text: &str) -> HotkeyCombo {
    HotkeyCombo::parse_persistent(text).expect("测试组合必须是可持久化的合法弦")
}

#[test]
fn 路径拼法与任务书一致() {
    let base = Path::new(r"C:\Users\example\AppData\Local");
    assert_eq!(
        default_db_path(base),
        Path::new(r"C:\Users\example\AppData\Local\AdaptiveWM\adaptive-wm.db")
    );
    assert_eq!(
        legacy_settings_path(base),
        Path::new(r"C:\Users\example\AppData\Local\AdaptiveWM\settings.json")
    );
    assert_eq!(
        legacy_profiles_db_path(base),
        Path::new(r"C:\Users\example\AppData\Local\AdaptiveWM\profiles.db")
    );
    assert_eq!(
        legacy_dir(base),
        Path::new(r"C:\Users\example\AppData\Local\AdaptiveWM")
    );
}

#[test]
fn 新库默认值与设置往返() {
    let dir = TempDir::new("settings-roundtrip");
    let db_path = dir.path().join("nested").join("adaptive-wm.db");
    assert!(!db_path.exists());
    let mut store = SettingsStore::open(&db_path).expect("新建库自动建父目录并初始化");
    assert_eq!(
        store.get_settings().expect("读默认设置"),
        AppSettings::default()
    );
    let written = AppSettings {
        window_background: WindowBackground::Acrylic,
        motion_level: MotionLevel::Reduced,
    };
    assert_eq!(store.set_settings(written).expect("写设置"), written);
    drop(store);
    let reopened = SettingsStore::open(&db_path).expect("重开库");
    assert_eq!(reopened.get_settings().expect("重开读设置"), written);
}

#[test]
fn 显式解绑重启后仍为解绑() {
    // 反例锁定：旧版 validate 把空串/缺失填回默认导致“解绑复活”，新版须持久保持 None。
    let dir = TempDir::new("unbind-persists");
    let db_path = dir.path().join("adaptive-wm.db");
    {
        let mut store = SettingsStore::open(&db_path).expect("开库");
        let mut table = default_stored_table();
        table.insert(HotkeyAction::Fit, None);
        let read_back = store.set_hotkey_bindings(&table).expect("保存解绑表");
        assert_eq!(read_back.get(&HotkeyAction::Fit), Some(&None));
    }
    let reopened = SettingsStore::open(&db_path).expect("重开库");
    let table = reopened.get_hotkey_bindings().expect("重开读热键表");
    assert_eq!(table.get(&HotkeyAction::Fit), Some(&None));
    assert_eq!(
        table.get(&HotkeyAction::Save),
        Some(&Some(HotkeyAction::Save.default_combo()))
    );
}

#[test]
fn 热键表缺失动作视为解绑且落规范化字符串() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let mut table: StoredHotkeyTable = StoredHotkeyTable::new();
    table.insert(HotkeyAction::Save, Some(combo("alt+ctrl+s")));
    let read_back = store.set_hotkey_bindings(&table).expect("整表写入");
    assert_eq!(read_back.len(), 10);
    assert_eq!(
        read_back
            .get(&HotkeyAction::Save)
            .and_then(|c| *c)
            .map(|c| c.to_config_string())
            .as_deref(),
        Some("Ctrl+Alt+S")
    );
    assert_eq!(read_back.get(&HotkeyAction::Fit), Some(&None));
}

#[test]
fn 保存非持久化组合被拒绝且库零改动() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let before = store.get_hotkey_bindings().expect("改动前热键表");
    let shift_only = HotkeyCombo::parse("Shift+F").expect("Shift+F 能解析但不持久");
    assert!(!shift_only.is_persistent());
    let mut table = before.clone();
    table.insert(HotkeyAction::Fit, Some(shift_only));
    match store.set_hotkey_bindings(&table) {
        Err(StoreError::HotkeyNotPersistent { action, chord }) => {
            assert_eq!(action, HotkeyAction::Fit);
            assert_eq!(chord, shift_only);
        }
        other => panic!("应为 HotkeyNotPersistent，实际 {other:?}"),
    }
    assert_eq!(store.get_hotkey_bindings().expect("拒绝后读表"), before);
}

#[test]
fn 保存保留键被拒绝且库零改动() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let before = store.get_hotkey_bindings().expect("改动前热键表");
    let mut table = before.clone();
    table.insert(HotkeyAction::Fit, Some(combo("Win+L")));
    match store.set_hotkey_bindings(&table) {
        Err(StoreError::HotkeyReserved { hits }) => {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].action, "fit");
        }
        other => panic!("应为 HotkeyReserved，实际 {other:?}"),
    }
    assert_eq!(store.get_hotkey_bindings().expect("拒绝后读表"), before);
}

#[test]
fn 保存规范化重复被拒绝且库零改动() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let before = store.get_hotkey_bindings().expect("改动前热键表");
    let mut table = before.clone();
    // 同一组合的另一种写法（小写、序不同）规范化后与 fit 默认键重复。
    table.insert(HotkeyAction::Save, Some(combo("alt+ctrl+f")));
    match store.set_hotkey_bindings(&table) {
        Err(StoreError::HotkeyConflict { groups }) => {
            assert_eq!(groups.len(), 1);
            assert_eq!(
                groups[0].actions,
                vec!["fit".to_string(), "save".to_string()]
            );
        }
        other => panic!("应为 HotkeyConflict，实际 {other:?}"),
    }
    assert_eq!(store.get_hotkey_bindings().expect("拒绝后读表"), before);
}

#[test]
fn 隐私名单空列表仍强制保留内置应用() {
    let mut store = SettingsStore::open_in_memory().expect("开内存库");
    let read_back = store.set_local_only_apps(&[]).expect("写空隐私名单");
    assert_eq!(read_back, vec!["wechat.exe", "weixin.exe"]);
    let normalized = store
        .set_local_only_apps(&[
            "  Code.EXE ".to_string(),
            "code.exe".to_string(),
            "WeChat.EXE".to_string(),
            String::new(),
        ])
        .expect("写带空白与重复的名单");
    assert_eq!(normalized, vec!["wechat.exe", "weixin.exe", "code.exe"]);
    assert_eq!(store.get_local_only_apps().expect("读隐私名单"), normalized);
}

#[test]
fn 高于当前版本的库被拒绝打开() {
    let dir = TempDir::new("future-version");
    let db_path = dir.path().join("future.db");
    {
        let conn = Connection::open(&db_path).expect("建未来版本库");
        conn.execute_batch("PRAGMA user_version = 99; CREATE TABLE t (x INTEGER);")
            .expect("写入未来版本标记");
    }
    match SettingsStore::open(&db_path) {
        Err(StoreError::UnsupportedSchemaVersion { found }) => assert_eq!(found, 99),
        Err(other) => panic!("应为 UnsupportedSchemaVersion，实际 {other:?}"),
        Ok(_) => panic!("应为 UnsupportedSchemaVersion，实际却成功打开"),
    }
}
