//! 旧版 `settings.json` 的一次性只读导入与热键降级解析。
//!
//! 宽进不崩是旧版的生存原则：文件损坏、字段类型不对都不能让新版起不来，
//! 但降级必须留下结构化警告（稳定码）而非旧版的静默吞掉，让上层与日志
//! 知道发生过什么、且不暴露路径或文件内容。

use std::fs;
use std::path::Path;

use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::Value;

use crate::legacy_settings::{resolve_legacy_settings, ResolvedSettings};
use crate::schema::{normalize_local_only_apps, now_ms, UNTOUCHED};
use crate::store::SettingsStore;
use crate::types::{
    HotkeyAction, ImportStatus, ImportWarning, ImportWarningCode, LegacyImportReport,
    LegacyImportSource, LegacySourceReport, StoreError,
};

/// 旧版设置文件名（`legacy_dir` 下）。
pub(crate) const LEGACY_SETTINGS_FILENAME: &str = "settings.json";
/// 旧版尺寸库文件名（`legacy_dir` 下），由 `legacy_profiles` 导入。
pub(crate) const LEGACY_PROFILES_FILENAME: &str = "profiles.db";

impl SettingsStore {
    /// 一次性只读导入旧版 `settings.json` 与 `profiles.db`（幂等）。
    ///
    /// 两来源独立成败：一个来源损坏不影响另一个导入。已有导入标记的来源
    /// 返回 `AlreadyDone` 且不改动现有新版数据；来源不存在返回 `NotFound`
    /// 且不写标记（旧文件之后出现仍可再导入）；损坏返回 `CorruptedFallback`
    /// 并写标记。暂时不可用则返回 Deferred，保留下次重试机会。旧文件只读。
    pub fn import_legacy_if_needed(
        &mut self,
        legacy_dir: &Path,
    ) -> Result<LegacyImportReport, StoreError> {
        let settings_json =
            self.import_settings_json(&legacy_dir.join(LEGACY_SETTINGS_FILENAME))?;
        self.legacy_privacy_pending = settings_json.status == ImportStatus::Deferred;
        let profiles_db = self.import_profiles_db(&legacy_dir.join(LEGACY_PROFILES_FILENAME))?;
        Ok(LegacyImportReport {
            settings_json,
            profiles_db,
        })
    }

    /// 导入 `settings.json`：解析、迁移、降级解析都在内存里完成，
    /// 全部结果在单个事务内落库（设置 + 热键 + 隐私合并 + 标记）。
    fn import_settings_json(&mut self, path: &Path) -> Result<LegacySourceReport, StoreError> {
        let source = LegacyImportSource::SettingsJson;
        if let Some(count) = self.import_meta_count(source)? {
            return Ok(done_report(source, count));
        }
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(not_found_report(source));
            }
            Err(_) => return Ok(deferred_report(source)),
        };
        let parsed: Result<Value, _> = serde_json::from_slice(without_utf8_bom(&bytes));
        let Value::Object(obj) = parsed.unwrap_or(Value::Null) else {
            // 损坏或顶层非对象：保留现值（新库即默认值），记标记不再重复尝试。
            return self.corrupted_settings_report(source, ImportWarningCode::CorruptedJson);
        };
        let resolved = resolve_legacy_settings(&obj);
        let imported_count = self.apply_imported_settings(&resolved, source)?;
        Ok(LegacySourceReport {
            source,
            status: ImportStatus::Imported,
            imported_count,
            warnings: resolved.warnings,
        })
    }

    /// 损坏回退：不落任何业务数据（保留现值，新库即默认值），只写导入标记，
    /// 防止每次启动都重复读坏文件并重复警告。
    fn corrupted_settings_report(
        &mut self,
        source: LegacyImportSource,
        code: ImportWarningCode,
    ) -> Result<LegacySourceReport, StoreError> {
        let warnings = vec![ImportWarning::general(code)];
        self.record_import_meta(source, ImportStatus::CorruptedFallback, 0, &warnings)?;
        Ok(LegacySourceReport {
            source,
            status: ImportStatus::CorruptedFallback,
            imported_count: 0,
            warnings,
        })
    }

    /// 把解析结果与导入标记写进同一事务（要么全有、要么全无，不留半写状态）。
    fn apply_imported_settings(
        &mut self,
        resolved: &ResolvedSettings,
        source: LegacyImportSource,
    ) -> Result<usize, StoreError> {
        // 旧来源晚于首次启动才可读时，不覆盖用户已经改过的配置。
        // 热键有整表去重约束，不能从旧表逐项补回用户主动解绑的键。
        let now = now_ms();
        let tx = self.conn.transaction()?;
        let apply_hotkeys: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM hotkey_bindings WHERE updated_at_ms <> ?1)",
            params![UNTOUCHED],
            |row| row.get(0),
        )?;
        let imported_count = if apply_hotkeys {
            resolved.bound_count()
        } else {
            0
        };
        tx.execute(
            "UPDATE app_settings SET motion_level = ?1, updated_at_ms = ?2 \
             WHERE id = 1 AND updated_at_ms = ?3",
            params![resolved.motion_level.as_str(), now, UNTOUCHED],
        )?;
        if apply_hotkeys {
            for action in HotkeyAction::ALL {
                let chord = resolved
                    .hotkey_table
                    .get(&action)
                    .and_then(|c| *c)
                    .map(|c| c.to_config_string());
                tx.execute(
                    "INSERT INTO hotkey_bindings (action, chord, updated_at_ms) VALUES (?1, ?2, ?3) \
                     ON CONFLICT (action) DO UPDATE SET \
                         chord = excluded.chord, updated_at_ms = excluded.updated_at_ms",
                    params![action.as_str(), chord, now],
                )?;
            }
        }
        // 只补充旧名单，不删除新版条目。
        for app in normalize_local_only_apps(resolved.privacy_apps.iter().map(String::as_str)) {
            tx.execute(
                "INSERT OR IGNORE INTO privacy_apps (app_id) VALUES (?1)",
                params![app],
            )?;
        }
        insert_import_meta(
            &tx,
            source,
            ImportStatus::Imported,
            imported_count,
            resolved.warnings.len(),
            now,
        )?;
        tx.commit()?;
        Ok(imported_count)
    }

    /// 读已有的导入标记计数；有标记即已导入过（幂等短路的判据）。
    pub(crate) fn import_meta_count(
        &self,
        source: LegacyImportSource,
    ) -> Result<Option<usize>, StoreError> {
        let count: Option<i64> = self
            .conn
            .query_row(
                "SELECT imported_count FROM legacy_import_meta WHERE source = ?1",
                params![source.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(count.map(|c| usize::try_from(c).unwrap_or(0)))
    }

    /// 单独写一条导入标记（损坏回退等“不落业务数据”的路径用）。
    pub(crate) fn record_import_meta(
        &mut self,
        source: LegacyImportSource,
        status: ImportStatus,
        imported_count: usize,
        warnings: &[ImportWarning],
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        insert_import_meta(
            &tx,
            source,
            status,
            imported_count,
            warnings.len(),
            now_ms(),
        )?;
        tx.commit()?;
        Ok(())
    }
}

pub(crate) fn without_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// 暂时读不到不能证明文件损坏，不写标记，也不记录文件名或错误原文。
pub(crate) fn deferred_report(source: LegacyImportSource) -> LegacySourceReport {
    LegacySourceReport {
        source,
        status: ImportStatus::Deferred,
        imported_count: 0,
        warnings: vec![ImportWarning::general(ImportWarningCode::SourceUnavailable)],
    }
}

/// `NotFound` 报告：不写导入标记，旧文件之后出现仍可再导入。
pub(crate) fn not_found_report(source: LegacyImportSource) -> LegacySourceReport {
    LegacySourceReport {
        source,
        status: ImportStatus::NotFound,
        imported_count: 0,
        warnings: Vec::new(),
    }
}

/// `AlreadyDone` 报告：计数取回标记里的原值，警告不重复（本次什么都没尝试）。
pub(crate) fn done_report(source: LegacyImportSource, imported_count: usize) -> LegacySourceReport {
    LegacySourceReport {
        source,
        status: ImportStatus::AlreadyDone,
        imported_count,
        warnings: Vec::new(),
    }
}

/// 在调用方事务内写导入标记（与业务数据同事务落盘）。
pub(crate) fn insert_import_meta(
    tx: &Transaction<'_>,
    source: LegacyImportSource,
    status: ImportStatus,
    imported_count: usize,
    warning_count: usize,
    now: i64,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO legacy_import_meta (source, status, imported_at_ms, imported_count, warning_count) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            source.as_str(),
            status.as_str(),
            now,
            i64::try_from(imported_count).unwrap_or(i64::MAX),
            i64::try_from(warning_count).unwrap_or(i64::MAX)
        ],
    )?;
    Ok(())
}
