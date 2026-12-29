mod common;

use rusqlite::Connection;
use wm_store::{SettingsStore, TrayChange::*, TrayGrant, TrayMemoryError};

const APP: &str = "app_0123456789abcdef0123456789abcdef";

#[test]
fn restart_remembers_only_explicit_choices_and_revocation_keeps_exceptions() {
    let root = common::TempDir::new("tray");
    let path = root.path().join("test.db");
    let open = || SettingsStore::open(&path).unwrap();
    let mut state = open().get_tray_memory().unwrap();
    assert_eq!(state.grant(), TrayGrant::Off);
    for (change, grant, skip) in [
        (Remember, TrayGrant::Active, false),
        (AlwaysSkip(APP.into()), TrayGrant::Active, true),
        (Pause, TrayGrant::Paused, true),
        (Resume, TrayGrant::Active, true),
        (Pause, TrayGrant::Paused, true),
        (Revoke, TrayGrant::Off, true),
        (Remember, TrayGrant::Active, true),
        (Restore(APP.into()), TrayGrant::Active, false),
    ] {
        let saved = open().change_tray_memory(&state, change).unwrap();
        state = open().get_tray_memory().unwrap();
        assert!(saved == state);
        assert_eq!(state.grant(), grant);
        assert_eq!(state.skips(APP), skip);
    }
}

#[test]
fn old_confirmation_cannot_undo_a_revoke_or_overwrite_a_new_exception() {
    let root = common::TempDir::new("stale");
    let path = root.path().join("test.db");
    let mut store = SettingsStore::open(&path).unwrap();
    let mut other = SettingsStore::open(&path).unwrap();
    let off = store.get_tray_memory().unwrap();
    assert!(store.change_tray_memory(&off, Resume).is_err());
    let on = store.change_tray_memory(&off, Remember).unwrap();
    let skip = other
        .change_tray_memory(&on, AlwaysSkip(APP.into()))
        .unwrap();
    assert!(matches!(
        store.change_tray_memory(&on, Pause),
        Err(TrayMemoryError::Changed)
    ));
    let back = other
        .change_tray_memory(&skip, Restore(APP.into()))
        .unwrap();
    other.change_tray_memory(&back, Revoke).unwrap();
    assert!(matches!(
        store.change_tray_memory(&off, Remember),
        Err(TrayMemoryError::Changed)
    ));
    assert_eq!(store.get_tray_memory().unwrap().grant(), TrayGrant::Off);
}

#[test]
fn invalid_or_ambiguous_data_cannot_grant_access_or_drop_exceptions() {
    let root = common::TempDir::new("bad");
    let path = root.path().join("test.db");
    let mut store = SettingsStore::open(&path).unwrap();
    let off = store.get_tray_memory().unwrap();
    for key in [
        "sample.exe",
        "app_1",
        &APP.to_uppercase(),
        "C:\\test\\sample.exe",
    ] {
        assert!(store
            .change_tray_memory(&off, AlwaysSkip(key.into()))
            .is_err());
    }
    let on = store.change_tray_memory(&off, Remember).unwrap();
    let db = Connection::open(&path).unwrap();
    let original: String = db
        .query_row("SELECT payload FROM tray_memory", [], |row| row.get(0))
        .unwrap();
    let good: serde_json::Value = serde_json::from_str(&original).unwrap();
    for malformed in [
        r#"[1,1,"active",[]]"#,
        r#"{"version":1,"revision":1,"grant":{"active":null},"skipped":[]}"#,
    ] {
        db.execute("UPDATE tray_memory SET payload=?1", [malformed])
            .unwrap();
        assert!(store.get_tray_memory().is_err());
    }
    for (field, value) in [
        ("version", serde_json::json!(2)),
        ("skipped", serde_json::json!([APP, APP])),
        ("skipped", serde_json::json!(["private.exe"])),
        ("grant", serde_json::json!("unknown")),
        ("extra", serde_json::json!(true)),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        db.execute("UPDATE tray_memory SET payload=?1", [bad.to_string()])
            .unwrap();
        assert!(store.get_tray_memory().is_err());
        assert!(store.change_tray_memory(&on, Remember).is_err());
    }
}

#[test]
fn rejected_commit_never_publishes_a_grant() {
    let root = common::TempDir::new("rollback");
    let path = root.path().join("test.db");
    let mut store = SettingsStore::open(&path).unwrap();
    let prior = store.get_tray_memory().unwrap();
    let off = store
        .change_tray_memory(&prior, AlwaysSkip(APP.into()))
        .unwrap();
    Connection::open(&path).unwrap().execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON tray_memory BEGIN SELECT RAISE(ABORT,'test'); END;"
    ).unwrap();
    assert!(store.change_tray_memory(&off, Remember).is_err());
    assert!(store.get_tray_memory().unwrap() == off);
}

#[test]
fn old_database_without_memory_is_off_until_confirmed() {
    let root = common::TempDir::new("prior-version");
    let path = root.path().join("test.db");
    drop(SettingsStore::open(&path).unwrap());
    let db = Connection::open(&path).unwrap();
    db.execute_batch("DROP TABLE IF EXISTS tray_memory")
        .unwrap();
    let mut store = SettingsStore::open(&path).unwrap();
    let off = store.get_tray_memory().unwrap();
    assert_eq!(off.grant(), TrayGrant::Off);
    store.change_tray_memory(&off, Remember).unwrap();
    drop(store);
    let store = SettingsStore::open(&path).unwrap();
    assert_eq!(store.get_tray_memory().unwrap().grant(), TrayGrant::Active);
}

#[test]
fn expired_permission_rolls_back_before_commit_even_after_restart() {
    let root = common::TempDir::new("tray-guard");
    let path = root.path().join("test.db");
    let open = || SettingsStore::open(&path).unwrap();
    let mut before = open().get_tray_memory().unwrap();
    for action in [
        Remember,
        AlwaysSkip(APP.into()),
        Pause,
        Resume,
        Restore(APP.into()),
    ] {
        let saved = open()
            .change_tray_memory_if(&before, action, || false)
            .unwrap();
        assert!(saved.is_none());
        assert!(open().get_tray_memory().unwrap() == before);
        let next = match (before.grant(), before.skips(APP)) {
            (TrayGrant::Off, _) => Remember,
            (TrayGrant::Active, false) => AlwaysSkip(APP.into()),
            (TrayGrant::Active, true) => Pause,
            (TrayGrant::Paused, _) => Resume,
        };
        before = open().change_tray_memory(&before, next).unwrap();
    }
}
