//! 旧版 `profiles.db` 的一次性只读导入。
//!
//! 只读是硬约束：以 `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only` 打开，
//! 全程不在旧目录生成 `-wal`/`-shm`，导入前后旧文件逐字节不变。
//! 旧库缺表或损坏时按“可用表导入 + 警告”降级，绝不 panic 或整批失败。

use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, Transaction};

use crate::imported::{ImportedEnvelope, ImportedProfile};
use crate::legacy_import::{deferred_report, done_report, insert_import_meta, not_found_report};
use crate::legacy_rows::{row_to_envelope, row_to_profile};
use crate::schema::now_ms;
use crate::store::SettingsStore;
use crate::types::{
    ImportStatus, ImportWarning, ImportWarningCode, LegacyImportSource, LegacySourceReport,
    StoreError,
};

impl SettingsStore {
    /// 导入 `profiles.db`：逐行验证旧表行，合法行以 `INSERT OR IGNORE`
    /// 在单事务内写入 `imported_*` 表并记标记；坏行跳过并按行记警告。
    pub(crate) fn import_profiles_db(
        &mut self,
        path: &Path,
    ) -> Result<LegacySourceReport, StoreError> {
        let source = LegacyImportSource::ProfilesDb;
        if let Some(count) = self.import_meta_count(source)? {
            return Ok(done_report(source, count));
        }
        match path.try_exists() {
            Ok(false) => return Ok(not_found_report(source)),
            Err(_) => return Ok(deferred_report(source)),
            Ok(true) => {}
        }
        // 先把旧库全部读完并关闭连接，再开写事务：避免读旧库时占用新库事务，
        // 也保证旧连接及时释放（只读的 `-wal`/`-shm` 风险随连接关闭消失）。
        let Ok(read) = read_legacy_tables(path) else {
            // 整个来源推迟，不把只读完第一张表的快照永久标成成功。
            return Ok(deferred_report(source));
        };
        let status = if read.any_table {
            ImportStatus::Imported
        } else {
            ImportStatus::CorruptedFallback
        };
        let imported_count = self.apply_profiles_import(
            source,
            status,
            &read.profiles,
            &read.envelopes,
            read.warnings.len(),
        )?;
        Ok(LegacySourceReport {
            source,
            status,
            imported_count,
            warnings: read.warnings,
        })
    }

    /// 单事务写入两类导入行并记标记；`INSERT OR IGNORE` 的重复行不计入计数
    /// （以每句执行后的实际变更行数为准）。
    fn apply_profiles_import(
        &mut self,
        source: LegacyImportSource,
        status: ImportStatus,
        profiles: &[ImportedProfile],
        envelopes: &[ImportedEnvelope],
        warning_count: usize,
    ) -> Result<usize, StoreError> {
        let mut imported_count = 0usize;
        let tx = self.conn.transaction()?;
        for profile in profiles {
            imported_count += insert_imported_profile(&tx, profile)?;
        }
        for envelope in envelopes {
            imported_count += insert_imported_envelope(&tx, envelope)?;
        }
        insert_import_meta(&tx, source, status, imported_count, warning_count, now_ms())?;
        tx.commit()?;
        Ok(imported_count)
    }
}

/// 旧库两张表的全部内存读结果（落库前的一次性快照）。
struct LegacyTablesRead {
    profiles: Vec<ImportedProfile>,
    envelopes: Vec<ImportedEnvelope>,
    warnings: Vec<ImportWarning>,
    any_table: bool,
}

/// 在同一个只读事务中读两张表，避免两次查询之间旧版又写入新数据。
fn read_legacy_tables(path: &Path) -> rusqlite::Result<LegacyTablesRead> {
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // 明确沿用 rusqlite 0.32 默认的五秒等待。超时后交给下次启动，不再等第二遍。
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA query_only = ON")?;
    let tx = conn.transaction()?;
    let profiles = read_table(
        &tx,
        "SELECT process_name, class_name, title_rule, res_w, res_h, dpi, \
                source, width, height, anchor, score, updated_at \
         FROM profiles \
         ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source",
        ImportWarningCode::ProfilesTableUnavailable,
        ImportWarningCode::InvalidProfileRow,
        row_to_profile,
    )?;
    let envelopes = read_table(
        &tx,
        "SELECT app_id, tiers_json, height_rule, source, min_width, min_height, \
                saturation_width, aspect_ratio, dpi, updated_at \
         FROM envelopes ORDER BY app_id",
        ImportWarningCode::EnvelopesTableUnavailable,
        ImportWarningCode::InvalidEnvelopeRow,
        row_to_envelope,
    )?;
    tx.commit()?;
    let mut warnings = profiles.warnings;
    warnings.extend(envelopes.warnings);
    Ok(LegacyTablesRead {
        profiles: profiles.rows,
        envelopes: envelopes.rows,
        warnings,
        any_table: profiles.available || envelopes.available,
    })
}

fn insert_imported_profile(
    tx: &Transaction<'_>,
    profile: &ImportedProfile,
) -> Result<usize, StoreError> {
    tx.execute(
        "INSERT OR IGNORE INTO imported_profiles (process_name, class_name, title_rule, \
                res_w, res_h, dpi, source, width, height, anchor, score, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            profile.process_name,
            profile.class_name,
            profile.title_rule.clone().unwrap_or_default(),
            profile.res_w,
            profile.res_h,
            profile.dpi,
            profile.source,
            profile.width,
            profile.height,
            profile.anchor,
            profile.score,
            profile.updated_at
        ],
    )?;
    Ok(usize::try_from(tx.changes()).unwrap_or(0))
}

/// 插入一行导入包络，返回真实插入行数。
fn insert_imported_envelope(
    tx: &Transaction<'_>,
    envelope: &ImportedEnvelope,
) -> Result<usize, StoreError> {
    tx.execute(
        "INSERT OR IGNORE INTO imported_envelopes (app_id, tiers_json, height_rule, source, \
                min_width, min_height, saturation_width, aspect_ratio, dpi, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            envelope.app_id,
            envelope.tiers_json,
            envelope.height_rule,
            envelope.source,
            envelope.min_width,
            envelope.min_height,
            envelope.saturation_width,
            envelope.aspect_ratio,
            envelope.dpi,
            envelope.updated_at
        ],
    )?;
    Ok(usize::try_from(tx.changes()).unwrap_or(0))
}

struct TableRead<T> {
    rows: Vec<T>,
    warnings: Vec<ImportWarning>,
    available: bool,
}

// 扫描中 BUSY、LOCKED、I/O 等必须一直传到来源入口，不可吞成坏行。
fn corrupt_table(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    matches!(
        error.sqlite_error_code(),
        Some(DatabaseCorrupt | NotADatabase)
    )
}

// 仅在准备固定 SELECT 时将 SQLITE_ERROR 当成旧版缺表或缺列。
// SQLite 能定位列名时，rusqlite 用 SqlInputError 携带同一错误码。
fn missing_schema(error: &rusqlite::Error) -> bool {
    match error {
        rusqlite::Error::SqliteFailure(error, _) | rusqlite::Error::SqlInputError { error, .. } => {
            error.extended_code == rusqlite::ffi::SQLITE_ERROR
        }
        _ => false,
    }
}

fn read_table<T>(
    conn: &Connection,
    sql: &str,
    missing: ImportWarningCode,
    invalid: ImportWarningCode,
    decode: fn(&rusqlite::Row<'_>) -> Result<T, ()>,
) -> rusqlite::Result<TableRead<T>> {
    let unavailable = || TableRead {
        rows: Vec::new(),
        warnings: vec![ImportWarning::general(missing)],
        available: false,
    };
    let mut stmt = match conn.prepare(sql) {
        Ok(stmt) => stmt,
        Err(error) if missing_schema(&error) || corrupt_table(&error) => return Ok(unavailable()),
        Err(error) => return Err(error),
    };
    let mut rows = match stmt.query([]) {
        Ok(rows) => rows,
        Err(error) if corrupt_table(&error) => return Ok(unavailable()),
        Err(error) => return Err(error),
    };
    let mut out = TableRead {
        rows: Vec::new(),
        warnings: Vec::new(),
        available: true,
    };
    loop {
        match rows.next() {
            Ok(Some(row)) => match decode(row) {
                Ok(record) => out.rows.push(record),
                Err(()) => out.warnings.push(ImportWarning::general(invalid)),
            },
            Ok(None) => break,
            Err(error) if corrupt_table(&error) => {
                // 旧库扫描中途损坏，保留已读取的合法行。
                out.warnings.push(ImportWarning::general(invalid));
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(out)
}
