//! 智能托盘的长期选择。一次性许可、临时跳过和观察结果不进入此表。
//! 与原有单应用规则分开，读取失败时调用方必须停止自动适配，不能按空名单继续。
use crate::{SettingsStore, StoreError};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayGrant {
    #[default]
    Off,
    Active,
    Paused,
}

// 不提供 Debug 和公开的反序列化入口，避免输出标识或用任意快照替代明确操作。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TrayMemory {
    revision: u64,
    grant: TrayGrant,
    skipped: Vec<String>,
}

pub enum TrayChange {
    Remember,
    Pause,
    Resume,
    Revoke,
    AlwaysSkip(String),
    Restore(String),
}

#[derive(Debug)]
pub enum TrayMemoryError {
    Changed,
    InvalidChange,
    Store(StoreError),
}

impl From<rusqlite::Error> for TrayMemoryError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Store(err.into())
    }
}

// 版本随记录保存。旧程序即使更新其他设置也不会重写此记录。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    revision: u64,
    grant: TrayGrant,
    skipped: Vec<String>,
}

const MAX_SKIPS: usize = 1024;
const MAX_BYTES: usize = 65536;

fn valid_key(key: &str) -> bool {
    key.strip_prefix("app_")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

impl TrayMemory {
    pub fn grant(&self) -> TrayGrant {
        self.grant
    }

    /// 身份不可信时也禁止自动适配。
    pub fn skips(&self, key: &str) -> bool {
        !valid_key(key)
            || self
                .skipped
                .binary_search_by(|k| k.as_str().cmp(key))
                .is_ok()
    }

    fn apply(&mut self, change: TrayChange) -> Result<(), TrayMemoryError> {
        use TrayChange::*;
        use TrayGrant::*;
        let invalid = TrayMemoryError::InvalidChange;
        match change {
            Remember if self.grant == Off => self.grant = Active,
            Resume if self.grant == Paused => self.grant = Active,
            Pause if self.grant == Active => self.grant = Paused,
            Revoke if self.grant != Off => self.grant = Off,
            AlwaysSkip(key) if valid_key(&key) && self.skipped.len() < MAX_SKIPS => {
                let Err(i) = self.skipped.binary_search(&key) else {
                    return Err(invalid);
                };
                self.skipped.insert(i, key);
            }
            Restore(key) => {
                let Ok(i) = self.skipped.binary_search(&key) else {
                    return Err(invalid);
                };
                self.skipped.remove(i);
            }
            _ => return Err(invalid),
        }
        self.revision = self.revision.checked_add(1).ok_or(invalid)?;
        Ok(())
    }
}

fn corrupt() -> StoreError {
    StoreError::CorruptData {
        field: "tray_memory",
    }
}

fn read(conn: &Connection) -> Result<TrayMemory, StoreError> {
    // 旧库没有此扩展表。只读查询不创建表，也不将损坏的表当成空名单。
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='tray_memory' COLLATE NOCASE)",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(TrayMemory::default());
    }
    let value: Option<String> = conn
        .query_row(
            "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?1 THEN payload END
         FROM tray_memory WHERE id=1",
            [MAX_BYTES],
            |r| r.get(0),
        )
        .optional()?;
    let Some(text) = value else {
        return Ok(TrayMemory::default());
    };
    let row: Record = serde_json::from_str(&text).map_err(|_| corrupt())?;
    // 只接受本版本自己生成的规范对象。Serde 还可把数组解作结构体、对象解作枚举。
    if serde_json::to_string(&row).map_err(|_| corrupt())? != text
        || row.version != 1
        || row.revision == 0
        || row.skipped.len() > MAX_SKIPS
        || row.skipped.iter().any(|key| !valid_key(key))
        || row.skipped.windows(2).any(|p| p[0] >= p[1])
    {
        return Err(corrupt());
    }
    Ok(TrayMemory {
        revision: row.revision,
        grant: row.grant,
        skipped: row.skipped,
    })
}

/// 只读普通配置中的长期排除，不创建、迁移或继承授权。
pub fn read_tray_protection(root: &std::path::Path) -> Result<TrayMemory, StoreError> {
    let path = crate::default_db_path(root);
    if !path.try_exists()? {
        return Ok(TrayMemory::default());
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_millis(100))?;
    crate::schema::check_supported_version(&db)?;
    Ok(TrayMemory {
        skipped: read(&db)?.skipped,
        ..TrayMemory::default()
    })
}

impl SettingsStore {
    pub fn get_tray_memory(&self) -> Result<TrayMemory, StoreError> {
        read(&self.conn)
    }

    /// 比对确认时的完整状态。即使开关经过关、开又回到原值，旧确认也已失效。
    /// 事务提交前不更新调用方的快照。冲突时应重新展示，不能自动重放授权。
    pub fn change_tray_memory(
        &mut self,
        expected: &TrayMemory,
        change: TrayChange,
    ) -> Result<TrayMemory, TrayMemoryError> {
        self.change_tray_memory_if(expected, change, || true)?
            .ok_or(TrayMemoryError::InvalidChange)
    }

    /// 等待写锁时页面可能已关闭。写入并读回后，在同一事务内做最后一次核对。
    /// 回调只读本地原子标志，不做 I/O。撤销时返回 None，连首次建表也一并回滚。
    pub fn change_tray_memory_if(
        &mut self,
        expected: &TrayMemory,
        change: TrayChange,
        current: impl FnOnce() -> bool,
    ) -> Result<Option<TrayMemory>, TrayMemoryError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut next = read(&tx).map_err(TrayMemoryError::Store)?;
        if &next != expected {
            return Err(TrayMemoryError::Changed);
        }
        next.apply(change)?;
        let payload = serde_json::to_string(&Record {
            version: 1,
            revision: next.revision,
            grant: next.grant,
            skipped: next.skipped.clone(),
        })
        .map_err(|_| TrayMemoryError::InvalidChange)?;
        // 首次明确保存才建表。和首条授权同事务，对 v1/v2 升级库及已有 v3 库一致。
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS tray_memory (
                id INTEGER PRIMARY KEY CHECK (id = 1), payload TEXT NOT NULL
            )",
        )?;
        let written = tx.execute(
            "INSERT INTO tray_memory(id, payload) VALUES(1, ?1)
             ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
            [payload],
        )?;
        if written != 1 || read(&tx).map_err(TrayMemoryError::Store)? != next {
            return Err(TrayMemoryError::Store(corrupt()));
        }
        if !current() {
            tx.rollback()?;
            return Ok(None);
        }
        tx.commit()?;
        Ok(Some(next))
    }
}
