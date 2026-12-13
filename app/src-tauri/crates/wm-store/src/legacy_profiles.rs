//! 旧版 `profiles.db` 的一次性只读导入。
//!
//! 只读是硬约束：以 `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only` 打开，
//! 全程不在旧目录生成 `-wal`/`-shm`，导入前后旧文件逐字节不变。
//! 旧库缺表或损坏时按“可用表导入 + 警告”降级，绝不 panic 或整批失败。

use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, Transaction};

use crate::imported::{ImportedEnvelope, ImportedProfile};
use crate::legacy_import::{done_report, insert_import_meta, not_found_report};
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
        if !path.exists() {
            // 不缺失不记标记：旧库之后出现仍可导入（与 settings_json 同语义）。
            return Ok(not_found_report(source));
        }
        // 先把旧库全部读完并关闭连接，再开写事务：避免读旧库时占用新库事务，
        // 也保证旧连接及时释放（只读的 `-wal`/`-shm` 风险随连接关闭消失）。
        let read = read_legacy_tables(path);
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

/// 只读打开旧库并把两张表读完；打开失败统一降级为整库不可用的一条警告。
fn read_legacy_tables(path: &Path) -> LegacyTablesRead {
    match open_legacy_readonly(path) {
        Ok(conn) => {
            let profiles_read = read_profiles(&conn);
            let envelopes_read = read_envelopes(&conn);
            let any_table = profiles_read.available || envelopes_read.available;
            let mut warnings = profiles_read.warnings;
            warnings.extend(envelopes_read.warnings);
            LegacyTablesRead {
                profiles: profiles_read.rows,
                envelopes: envelopes_read.rows,
                warnings,
                any_table,
            }
        }
        Err(()) => LegacyTablesRead {
            profiles: Vec::new(),
            envelopes: Vec::new(),
            warnings: vec![ImportWarning::general(ImportWarningCode::SourceUnavailable)],
            any_table: false,
        },
    }
}

/// 插入一行导入配置，返回真实插入行数（被 IGNORE 时为 0）。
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

/// 以只读方式打开旧库并立刻切到 `query_only`（双保险：连接标志 + 会话级只读）。
/// 打不开返回 `Err(())` 由调用方统一降级，不把 rusqlite 错误细节带进报告。
fn open_legacy_readonly(path: &Path) -> Result<Connection, ()> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| ())?;
    conn.execute_batch("PRAGMA query_only = ON")
        .map_err(|_| ())?;
    Ok(conn)
}

/// 一次表读取的汇合结果（行 + 警告 + 表是否可用）。
struct TableRead<T> {
    rows: Vec<T>,
    warnings: Vec<ImportWarning>,
    available: bool,
}

/// 读旧 `profiles` 表：表不存在/不可读记整表警告；单行非法只跳该行并记一行警告。
fn read_profiles(conn: &Connection) -> TableRead<ImportedProfile> {
    let unavailable = TableRead {
        rows: Vec::new(),
        warnings: vec![ImportWarning::general(
            ImportWarningCode::ProfilesTableUnavailable,
        )],
        available: false,
    };
    let mut stmt = match conn.prepare(
        "SELECT process_name, class_name, title_rule, res_w, res_h, dpi, \
                source, width, height, anchor, score, updated_at \
         FROM profiles \
         ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return unavailable,
    };
    let mut rows_iter = match stmt.query([]) {
        Ok(iter) => iter,
        Err(_) => return unavailable,
    };
    let mut out = TableRead {
        rows: Vec::new(),
        warnings: Vec::new(),
        available: true,
    };
    loop {
        match rows_iter.next() {
            Ok(Some(row)) => match row_to_profile(row) {
                Ok(profile) => out.rows.push(profile),
                Err(()) => out
                    .warnings
                    .push(ImportWarning::general(ImportWarningCode::InvalidProfileRow)),
            },
            Ok(None) => break,
            Err(_) => {
                // 扫描中途损坏：已读行保留，余下行按一行坏行记账后停止。
                out.warnings
                    .push(ImportWarning::general(ImportWarningCode::InvalidProfileRow));
                break;
            }
        }
    }
    out
}

/// 读旧 `envelopes` 表（规则同 `profiles`）。
fn read_envelopes(conn: &Connection) -> TableRead<ImportedEnvelope> {
    let unavailable = TableRead {
        rows: Vec::new(),
        warnings: vec![ImportWarning::general(
            ImportWarningCode::EnvelopesTableUnavailable,
        )],
        available: false,
    };
    let mut stmt = match conn.prepare(
        "SELECT app_id, tiers_json, height_rule, source, min_width, min_height, \
                saturation_width, aspect_ratio, dpi, updated_at \
         FROM envelopes ORDER BY app_id",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return unavailable,
    };
    let mut rows_iter = match stmt.query([]) {
        Ok(iter) => iter,
        Err(_) => return unavailable,
    };
    let mut out = TableRead {
        rows: Vec::new(),
        warnings: Vec::new(),
        available: true,
    };
    loop {
        match rows_iter.next() {
            Ok(Some(row)) => match row_to_envelope(row) {
                Ok(envelope) => out.rows.push(envelope),
                Err(()) => out.warnings.push(ImportWarning::general(
                    ImportWarningCode::InvalidEnvelopeRow,
                )),
            },
            Ok(None) => break,
            Err(_) => {
                out.warnings.push(ImportWarning::general(
                    ImportWarningCode::InvalidEnvelopeRow,
                ));
                break;
            }
        }
    }
    out
}
