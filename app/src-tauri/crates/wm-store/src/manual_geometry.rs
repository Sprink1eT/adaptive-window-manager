//! 按应用保存的最近一次手动几何（#166）：最小持久化、启动预加载与内存快照读取。
//!
//! 只存不透明应用键、相对工作区的偏移、可见宽高、记录时 DPI 与不透明目标屏引用，
//! 供 #168 拔屏/混合 DPI 复核时判定能否摆放。任何字段非法或记录损坏都返回
//! “不可用于摆放”（快照查询为 `None`、写入为错误），绝不猜测主屏或补默认值。
//! 这里完全独立于旧库导入：旧 `profiles`/`envelopes` 不参与手动几何缓存。

use std::collections::HashMap;

use rusqlite::params;
use rusqlite::types::ValueRef;

use crate::store::SettingsStore;
use crate::types::StoreError;

/// 不透明键的最大字节长度：足够容纳哈希/编号式键，又挡住把整段路径塞进来的滥用。
const MAX_OPAQUE_KEY_LEN: usize = 128;
/// 记录时 DPI 的合理范围（逻辑像素）：96=100%、144=150%，上下留出余量但挡住 0 与荒谬值。
const MIN_DPI: i32 = 48;
/// DPI 上界（见 `MIN_DPI` 说明）。
const MAX_DPI: i32 = 960;

/// 内存快照映射（锁粒度只护这张表，不护连接本身）。
pub(crate) type ManualGeometryCache = HashMap<String, ManualGeometry>;

/// 一条手动几何记录：一个应用最近一次手动调整结束后的几何与上下文。
/// 偏移是相对目标工作区的偏移（允许负值），不是绝对屏幕坐标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualGeometry {
    /// 不透明应用键（平台层映射，与 wm-core 的数值 `AppId` 对应；存储层精确匹配）。
    pub app_key: String,
    /// 相对工作区的水平偏移（可为负，如副屏或靠边工作区）。
    pub offset_x: i32,
    /// 相对工作区的垂直偏移（可为负）。
    pub offset_y: i32,
    /// 可见宽度（物理像素，须为正）。
    pub width: i32,
    /// 可见高度（物理像素，须为正）。
    pub height: i32,
    /// 记录时的 DPI。
    pub dpi: i32,
    /// 目标屏的不透明引用（仅本机可匹配，不存原始设备标识）。
    pub monitor_key: String,
}

impl ManualGeometry {
    /// 全字段校验：任一非法即整条拒绝（写入不落库、读取不入快照）。
    pub fn validate(&self) -> Result<(), StoreError> {
        validate_app_key(&self.app_key)?;
        validate_monitor_key(&self.monitor_key)?;
        if self.width <= 0 {
            return Err(invalid_field("manual_geometry.width"));
        }
        if self.height <= 0 {
            return Err(invalid_field("manual_geometry.height"));
        }
        if !(MIN_DPI..=MAX_DPI).contains(&self.dpi) {
            return Err(invalid_field("manual_geometry.dpi"));
        }
        // 偏移本身可负，但偏移+尺寸必须落在 i32 内，与 wm-core 的矩形合法性同口径。
        if i32::try_from(i64::from(self.offset_x) + i64::from(self.width)).is_err() {
            return Err(invalid_field("manual_geometry.offset_x"));
        }
        if i32::try_from(i64::from(self.offset_y) + i64::from(self.height)).is_err() {
            return Err(invalid_field("manual_geometry.offset_y"));
        }
        Ok(())
    }
}

/// 构造字段级非法错误（只带静态字段名，不回显原始文本）。
/// 复用既有 `CorruptData` 表达“该字段值不可用”：本单写界不含应用层
/// 对 `StoreError` 的穷举匹配，新增变体会让未接线的主程序无法编译。
fn invalid_field(field: &'static str) -> StoreError {
    StoreError::CorruptData { field }
}

/// 不透明键通用校验：非空、不超长、无空白/控制字符、无路径分隔或设备路径字符、
/// 非盘符样式、只含键面字符集。刻意不做小写化/去空白等规范化——带空白或大小写
/// 变体即视为非法或不同键，存储层绝不把它们折叠成同一个键（防同名不同程序碰撞）。
fn validate_opaque_key(key: &str, field: &'static str) -> Result<(), StoreError> {
    let invalid = || invalid_field(field);
    if key.is_empty()
        || key.len() > MAX_OPAQUE_KEY_LEN
        || key.starts_with('.')
        || key.ends_with('.')
    {
        return Err(invalid());
    }
    if key.trim() != key
        || key.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '\\' | '/' | '#' | '{' | '}')
        })
    {
        return Err(invalid());
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
    {
        return Err(invalid());
    }
    // 盘符样式（如 `C:...`）：首字符是字母、次字符是冒号。
    let bytes = key.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(invalid());
    }
    Ok(())
}

/// 应用键校验：在通用不透明键基础上拒绝进程名样式（`.exe` 后缀）。
/// 进程名（如 `notepad.exe`）不是不透明键，同名不同程序会借此碰撞，必须挡在库外。
fn validate_app_key(key: &str) -> Result<(), StoreError> {
    validate_opaque_key(key, "manual_geometry.app_key")?;
    if key.to_ascii_lowercase().ends_with(".exe") {
        return Err(invalid_field("manual_geometry.app_key"));
    }
    Ok(())
}

/// 目标屏引用校验：通用不透明键校验已拒绝 `\`、`#`、`{}` 等原始设备路径/GUID 字符，
/// 且空引用在此被拒——缺目标屏时绝不默认主屏；裸设备名样式（`DISPLAY` 前缀）同样拒绝，
/// 平台层须先把它映射成不透明引用再存入。
fn validate_monitor_key(key: &str) -> Result<(), StoreError> {
    validate_opaque_key(key, "manual_geometry.monitor_key")?;
    if key.to_ascii_uppercase().starts_with("DISPLAY") {
        return Err(invalid_field("manual_geometry.monitor_key"));
    }
    Ok(())
}

impl SettingsStore {
    /// 启动预加载：把库内全部有效手动几何读入内存快照，损坏行逐条跳过（不整库失败）。
    /// 结构性错误（如表不存在）仍返回错误，让开库 Fail-Closed 而非带空快照运行。
    pub(crate) fn preload_manual_geometry(&self) -> Result<(), StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT app_key, offset_x, offset_y, width, height, dpi, monitor_key \
             FROM manual_geometry ORDER BY app_key",
        )?;
        let mut rows = stmt.query([])?;
        let mut loaded = HashMap::new();
        while let Some(row) = rows.next()? {
            // 先借用 SQLite 原始值，避免在坏行校验之前对非法 UTF-8 执行有损或 panic 的转换。
            let values = (0..7)
                .map(|i| row.get_ref(i))
                .collect::<Result<Vec<_>, _>>()?;
            if let Ok(record) = values_to_record(&values) {
                loaded.insert(record.app_key.clone(), record);
            }
        }
        let mut cache = match self.manual_cache.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        // 完整读取成功才替换快照。查询失败仍返回错误。
        *cache = loaded;
        Ok(())
    }

    /// 内存快照查询（热路径）：精确匹配应用键、只读内存不碰 SQLite，
    /// 故外部连接持写锁时也不会被 `busy_timeout` 阻塞。无记录、键非法或记录
    /// 损坏（预加载已跳过）一律返回 `None` 表示不可用于摆放。
    pub fn get_manual_geometry(&self, app_key: &str) -> Option<ManualGeometry> {
        if validate_app_key(app_key).is_err() {
            return None;
        }
        let cache = match self.manual_cache.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        cache.get(app_key).cloned()
    }

    /// 当前内存快照全量（按应用键序）：供装配与诊断列举，不回查数据库。
    pub fn list_manual_geometry(&self) -> Vec<ManualGeometry> {
        let cache = match self.manual_cache.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut records: Vec<ManualGeometry> = cache.values().cloned().collect();
        records.sort_by(|a, b| a.app_key.cmp(&b.app_key));
        records
    }

    /// 保存某应用最近一次手动几何：先单事务落库，成功后才同步刷新内存快照。
    /// 校验失败或写库失败（锁竞争/只读等）直接返回错误且不触碰内存快照，
    /// 调用方拿到的仍是此前落盘事实对应的旧记录。
    pub fn put_manual_geometry(
        &mut self,
        record: &ManualGeometry,
    ) -> Result<ManualGeometry, StoreError> {
        record.validate()?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO manual_geometry \
                (app_key, offset_x, offset_y, width, height, dpi, monitor_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (app_key) DO UPDATE SET \
                 offset_x = excluded.offset_x, offset_y = excluded.offset_y, \
                 width = excluded.width, height = excluded.height, \
                 dpi = excluded.dpi, monitor_key = excluded.monitor_key",
            params![
                record.app_key,
                record.offset_x,
                record.offset_y,
                record.width,
                record.height,
                record.dpi,
                record.monitor_key
            ],
        )?;
        tx.commit()?;
        // 提交成功才刷新快照：落库失败时内存仍是旧事实，热路径不会读到半成品。
        let mut cache = match self.manual_cache.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        cache.insert(record.app_key.clone(), record.clone());
        Ok(record.clone())
    }
}

/// 把一行原始值还原成强类型记录并全字段校验；任一类型/范围不对即整行拒绝。
fn values_to_record(values: &[ValueRef<'_>]) -> Result<ManualGeometry, ()> {
    if values.len() != 7 {
        return Err(());
    }
    let record = ManualGeometry {
        app_key: as_text(&values[0])?,
        offset_x: as_i32(&values[1])?,
        offset_y: as_i32(&values[2])?,
        width: as_i32(&values[3])?,
        height: as_i32(&values[4])?,
        dpi: as_i32(&values[5])?,
        monitor_key: as_text(&values[6])?,
    };
    record.validate().map_err(|_| ())?;
    Ok(record)
}

/// SQLite 值必须是 TEXT（整数/NULL 都不接受，与旧行读取同口径）。
fn as_text(value: &ValueRef<'_>) -> Result<String, ()> {
    match value {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ()),
        _ => Err(()),
    }
}

/// SQLite 值必须是能收窄到 i32 的 INTEGER（REAL/TEXT/NULL 都不接受）。
fn as_i32(value: &ValueRef<'_>) -> Result<i32, ()> {
    match value {
        ValueRef::Integer(raw) => i32::try_from(*raw).map_err(|_| ()),
        _ => Err(()),
    }
}
