//! 独立预览工具只取排除名单，不启动数据库初始化、迁移或旧版导入。
use crate::{default_db_path, legacy_settings_path, schema, StoreError};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::path::Path;

const MAX_LEGACY_SETTINGS_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Exclusions {
    #[serde(default)]
    local_only_apps: Vec<String>,
}

pub fn read_preview_exclusions(root: &Path) -> Result<Vec<String>, StoreError> {
    let mut names = Vec::new();
    let path = default_db_path(root);
    if path.try_exists()? {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_millis(100))?;
        schema::check_supported_version(&db)?;
        let mut stmt = db.prepare("SELECT app_id FROM privacy_apps")?;
        for row in stmt.query_map([], |row| row.get::<_, String>(0))? {
            names.push(row?);
        }
    }
    // 旧版与新版可能并存。取并集，读取失败时绝不静默当作空名单。
    let legacy = legacy_settings_path(root);
    if legacy.try_exists()? {
        if legacy.metadata()?.len() > MAX_LEGACY_SETTINGS_BYTES {
            return Err(StoreError::CorruptData {
                field: "local_only_apps",
            });
        }
        let data = std::fs::read(legacy)?;
        let old: Exclusions = serde_json::from_slice(crate::legacy_import::without_utf8_bom(&data))
            .map_err(|_| StoreError::CorruptData {
                field: "local_only_apps",
            })?;
        names.extend(old.local_only_apps);
    }
    Ok(schema::normalize_local_only_apps(
        names.iter().map(String::as_str),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_initialization_and_both_lists_are_respected() {
        let root = std::env::temp_dir().join(format!(
            "awm-preview-{}-{}",
            std::process::id(),
            schema::now_ms()
        ));
        assert!(read_preview_exclusions(&root)
            .unwrap()
            .contains(&"wechat.exe".to_string()));
        assert!(!root.exists());
        std::fs::create_dir_all(crate::legacy_dir(&root)).unwrap();
        let path = default_db_path(&root);
        Connection::open(&path).unwrap().execute_batch("CREATE TABLE privacy_apps(app_id TEXT); INSERT INTO privacy_apps VALUES('Browser.exe');").unwrap();
        let previous = std::fs::read(&path).unwrap();
        let settings = legacy_settings_path(&root);
        std::fs::write(&settings, br#"{"local_only_apps":["notes.exe"]}"#).unwrap();
        let names = read_preview_exclusions(&root).unwrap();
        assert!(names.iter().any(|s| s == "notes.exe"));
        assert!(names.iter().any(|s| s == "browser.exe"));
        assert_eq!(std::fs::read(path).unwrap(), previous);
        std::fs::write(&settings, b"invalid").unwrap();
        assert!(read_preview_exclusions(&root).is_err());
        std::fs::write(settings, vec![b' '; MAX_LEGACY_SETTINGS_BYTES as usize + 1]).unwrap();
        assert!(read_preview_exclusions(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
