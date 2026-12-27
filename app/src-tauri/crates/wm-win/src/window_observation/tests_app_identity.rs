//! #232 回归：商店包应用跨版本命中同一键，异包、同包异应用与未打包互不串用。
use super::app_identity::{app_key_from_reading, ProcessAppReading};
use super::app_key_from_executable_path;

const NOTEPAD_OLD: &str = r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2410.21.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe";
const NOTEPAD_NEW: &str = r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2609.11.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe";
const NOTEPAD_AUMID: &str = "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";

fn packaged<'a>(aumid: &'a str, image_path: &'a str) -> ProcessAppReading<'a> {
    ProcessAppReading::Packaged { aumid, image_path }
}

#[test]
fn packaged_app_keeps_one_key_across_versioned_install_paths() {
    let old = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_OLD)).expect("旧版应成键");
    let new = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_NEW)).expect("新版应成键");
    assert_eq!(old.as_str(), new.as_str(), "升级前后必须命中同一条记忆");
    assert_eq!(old.app_id(), new.app_id());
    assert!(old.as_str().starts_with("app_") && old.as_str().len() == 36);
    assert!(old.as_str()[4..].chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn packaged_key_is_case_insensitive_like_windows_app_ids() {
    let a = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_OLD)).expect("应成键");
    let b = app_key_from_reading(packaged(
        "microsoft.windowsnotepad_8WEKYB3D8BBWE!app",
        NOTEPAD_NEW,
    ))
    .expect("应成键");
    assert_eq!(a.as_str(), b.as_str());
}

#[test]
fn different_publisher_or_app_in_same_package_never_share_a_key() {
    let base = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_NEW)).expect("应成键");
    // 同名包、不同发布者（族名后缀不同）。
    let other_publisher = app_key_from_reading(packaged(
        "Microsoft.WindowsNotepad_0123456789abc!App",
        NOTEPAD_NEW,
    ))
    .expect("应成键");
    // 同一包内另一个应用（PRAID 不同），即使进程路径相同也必须区分。
    let other_app = app_key_from_reading(packaged(
        "Microsoft.WindowsNotepad_8wekyb3d8bbwe!Helper",
        NOTEPAD_NEW,
    ))
    .expect("应成键");
    assert_ne!(base.as_str(), other_publisher.as_str());
    assert_ne!(base.as_str(), other_app.as_str());
    assert_ne!(other_publisher.as_str(), other_app.as_str());
}

#[test]
fn packaged_key_never_collides_with_any_path_key() {
    let packaged_key = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_NEW)).expect("应成键");
    for path in [NOTEPAD_NEW, NOTEPAD_OLD, NOTEPAD_AUMID] {
        if let Some(path_key) = app_key_from_executable_path(path) {
            assert_ne!(packaged_key.as_str(), path_key.as_str());
        }
    }
}

#[test]
fn packaged_key_carries_only_the_current_path_key_for_migration() {
    let key = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_NEW)).expect("应成键");
    let current = app_key_from_executable_path(NOTEPAD_NEW).expect("应成键");
    assert_eq!(key.legacy_path_key(), Some(current.as_str()));
    // 迁移只认同一进程当下路径，绝不猜测其他版本路径。
    let old = app_key_from_executable_path(NOTEPAD_OLD).expect("应成键");
    assert_ne!(key.legacy_path_key(), Some(old.as_str()));
}

#[test]
fn unpackaged_app_keeps_the_existing_path_key_byte_for_byte() {
    let path = r"C:\Apps\Tool\tool.exe";
    let key =
        app_key_from_reading(ProcessAppReading::Unpackaged { image_path: path }).expect("应成键");
    let legacy = app_key_from_executable_path(path).expect("应成键");
    assert_eq!(key, legacy, "未打包应用不得改变现有记录键");
    assert_eq!(key.legacy_path_key(), None);
}

#[test]
fn shared_host_never_produces_a_path_package_or_migration_key() {
    for image_path in [
        r"\\?\C:\Windows\System32\ApplicationFrameHost.EXE",
        "C:/Windows/System32/WWAHost.exe",
    ] {
        assert_eq!(app_key_from_executable_path(image_path), None);
        assert_eq!(
            app_key_from_reading(ProcessAppReading::Unpackaged { image_path }),
            None
        );
        assert_eq!(
            app_key_from_reading(packaged(NOTEPAD_AUMID, image_path)),
            None
        );
    }
    assert!(app_key_from_executable_path(r"C:\Apps\WWAHost.exe\Editor.exe").is_some());
}

#[test]
fn malformed_or_unverifiable_package_identity_fails_closed() {
    for aumid in [
        "",
        "!App",
        "Microsoft.WindowsNotepad_8wekyb3d8bbwe!",
        "Microsoft.WindowsNotepad_8wekyb3d8bbwe",
        "A_b!App!Extra",
        r"C:\x_y!App",
        "Microsoft.WindowsNotepad_8wekyb3d8bbwe!A\u{0}pp",
        "Name!App",
    ] {
        assert_eq!(
            app_key_from_reading(packaged(aumid, NOTEPAD_NEW)),
            None,
            "包应用身份不合规时不得回退到路径或去版本路径: {aumid:?}"
        );
    }
    let too_long = format!("{}_8wekyb3d8bbwe!App", "a".repeat(200));
    assert_eq!(app_key_from_reading(packaged(&too_long, NOTEPAD_NEW)), None);
}

#[test]
fn packaged_identity_without_a_verified_current_path_fails_closed() {
    for path in ["Notepad.exe", "", r"C:\WindowsApps\"] {
        assert_eq!(
            app_key_from_reading(packaged(NOTEPAD_AUMID, path)),
            None,
            "当下路径不可核实时无法区分包内不同程序: {path:?}"
        );
    }
}

#[test]
fn child_process_inheriting_package_identity_gets_its_own_key() {
    // 包内全信任应用未脱离身份启动的子进程会继承父应用 AUMID，按程序名再区分。
    let parent = app_key_from_reading(packaged(NOTEPAD_AUMID, NOTEPAD_NEW)).expect("应成键");
    let child = app_key_from_reading(packaged(
        NOTEPAD_AUMID,
        r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2609.11.0_x64__8wekyb3d8bbwe\Notepad\Helper.exe",
    ))
    .expect("应成键");
    let outside_path = r"C:\Tools\other.exe";
    let outside = app_key_from_reading(packaged(NOTEPAD_AUMID, outside_path)).expect("应成键");
    assert_ne!(parent.as_str(), child.as_str());
    assert_ne!(parent.as_str(), outside.as_str());
    let own_legacy = app_key_from_executable_path(outside_path).expect("应成键");
    assert_eq!(
        outside.legacy_path_key(),
        Some(own_legacy.as_str()),
        "迁移来源始终是该进程自己的旧路径键，只迁回同一程序"
    );
}

#[test]
fn aumid_length_accepts_the_system_maximum_only() {
    let family = format!("{}_8wekyb3d8bbwe", "n".repeat(50));
    let max = format!("{family}!{}", "a".repeat(128 - family.len()));
    assert_eq!(max.chars().count(), 129);
    assert!(app_key_from_reading(packaged(&max, NOTEPAD_NEW)).is_some());
    let over = format!("{max}a");
    assert_eq!(app_key_from_reading(packaged(&over, NOTEPAD_NEW)), None);
}
