//! 77 契约一致性：本 crate 的枚举线缆值与默认设置必须与共享样例完全一致。

use std::fs;
use std::path::Path;

use serde_json::Value;
use wm_core::hotkey::default_bindings;
use wm_store::{AppSettings, HotkeyAction, MotionLevel, SettingsStore, WindowBackground};

fn load_contract() -> Value {
    // tests/ 在 crates/wm-store 下，上溯三级到 app/ 再进 ui 样例目录。
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ui/src/ipc/fixtures/contract-v1.json");
    let text = fs::read_to_string(&path).expect("读取 contract-v1.json 样例");
    serde_json::from_str(&text).expect("contract-v1.json 必须是合法 JSON")
}

fn enum_strings(contract: &Value, key: &str) -> Vec<String> {
    contract["enums"][key]
        .as_array()
        .expect("enums 段必须是数组")
        .iter()
        .map(|v| v.as_str().expect("枚举样例值必须是字符串").to_string())
        .collect()
}

#[test]
fn 枚举线缆值与契约样例完全一致() {
    let contract = load_contract();
    let backgrounds: Vec<&str> = WindowBackground::ALL.iter().map(|v| v.as_str()).collect();
    assert_eq!(
        backgrounds,
        enum_strings(&contract, "windowBackground"),
        "WindowBackground 线缆值漂移"
    );
    let motions: Vec<&str> = MotionLevel::ALL.iter().map(|v| v.as_str()).collect();
    assert_eq!(
        motions,
        enum_strings(&contract, "motionLevel"),
        "MotionLevel 线缆值漂移"
    );
    let actions: Vec<&str> = HotkeyAction::ALL.iter().map(|a| a.as_str()).collect();
    assert_eq!(
        actions,
        enum_strings(&contract, "hotkeyAction"),
        "HotkeyAction 线缆值漂移"
    );
    // 反向解析：样例每个值都必须能解析回变体（未知值返回 None 在此会被抓出）。
    for text in enum_strings(&contract, "windowBackground") {
        assert!(WindowBackground::from_str(&text).is_some(), "{text}");
    }
    for text in enum_strings(&contract, "motionLevel") {
        assert!(MotionLevel::from_str(&text).is_some(), "{text}");
    }
    for text in enum_strings(&contract, "hotkeyAction") {
        assert!(HotkeyAction::from_str(&text).is_some(), "{text}");
    }
}

#[test]
fn 默认设置与样例_get_settings_响应一致() {
    let contract = load_contract();
    let sample_settings = &contract["commands"]["get_settings"]["response"]["settings"];
    let serialized = serde_json::to_value(AppSettings::default()).expect("默认设置可序列化");
    assert_eq!(&serialized, sample_settings);
    // 新内存库读到的默认设置也必须与样例一致（不只是类型默认值）。
    let store = SettingsStore::open_in_memory().expect("打开内存库");
    let from_db = store.get_settings().expect("读取默认设置");
    assert_eq!(
        &serde_json::to_value(from_db).expect("库内设置可序列化"),
        sample_settings
    );
}

#[test]
fn 默认热键表与样例绑定列表一致() {
    let contract = load_contract();
    let sample = contract["commands"]["list_hotkey_bindings"]["response"]["bindings"]
        .as_array()
        .expect("样例绑定必须是数组");
    let defaults = default_bindings();
    assert_eq!(sample.len(), HotkeyAction::ALL.len());
    for (row, action) in sample.iter().zip(HotkeyAction::ALL) {
        assert_eq!(row["action"].as_str(), Some(action.as_str()));
        let combo = defaults
            .get(action.as_str())
            .expect("默认绑定含该动作")
            .to_config_string();
        assert_eq!(row["chord"].as_str(), Some(combo.as_str()));
    }
}
