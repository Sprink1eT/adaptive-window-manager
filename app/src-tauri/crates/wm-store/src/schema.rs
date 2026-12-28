//! 数据库模式：路径拼法、表结构、版本守卫与隐私名单规范化。
//!
//! 为什么用 SQLite 原生 `user_version` 而不是旧版的自定义版本表：原生字段
//! 不占一张表、也不怕旧二进制把版本表读错；高于当前版本的库在任何写入前
//! 就被拒绝（见 `check_supported_version`），避免静默损坏。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::Connection;

use crate::types::{
    default_stored_table, HotkeyAction, StoreError, BUILTIN_PRIVACY_APPS, CURRENT_SCHEMA_VERSION,
};

/// 本机数据根目录名（与旧版一致，便于新旧并存时认出同一产品）。
const APP_DIR_NAME: &str = "AdaptiveWM";

/// 新版数据库文件名：与旧版 `profiles.db`/`settings.json` 完全不重名，
/// 保证新旧并存与随时回退 v0.3。
const DB_FILENAME: &str = "adaptive-wm.db";
/// 旧版设置文件名（只读导入源）。
const LEGACY_SETTINGS_FILENAME: &str = "settings.json";
/// 旧版尺寸缓存文件名（只读导入源）。
const LEGACY_PROFILES_FILENAME: &str = "profiles.db";

/// `busy_timeout`：另一连接持锁时先等 5 秒而不是立刻报错（单机托盘应用足够）。
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// 默认新库路径：`<local_app_data>/AdaptiveWM/adaptive-wm.db`。
pub fn default_db_path(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_DIR_NAME).join(DB_FILENAME)
}

/// 旧版 `settings.json` 路径：`<local_app_data>/AdaptiveWM/settings.json`。
pub fn legacy_settings_path(local_app_data: &Path) -> PathBuf {
    local_app_data
        .join(APP_DIR_NAME)
        .join(LEGACY_SETTINGS_FILENAME)
}

/// 旧版 `profiles.db` 路径：`<local_app_data>/AdaptiveWM/profiles.db`。
pub fn legacy_profiles_db_path(local_app_data: &Path) -> PathBuf {
    local_app_data
        .join(APP_DIR_NAME)
        .join(LEGACY_PROFILES_FILENAME)
}

/// 旧版导入文件的目录名拼法（`import_legacy_if_needed` 的入参就是它）。
pub fn legacy_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_DIR_NAME)
}

/// 当前时间（Unix 毫秒）。时钟异常（系统时间早于纪元）时退回 0，不 panic。
pub(crate) fn now_ms() -> i64 {
    let millis = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis());
    i64::try_from(millis).unwrap_or(i64::MAX)
}

/// 隐私名单规范化：去空白、转小写、非空过滤、保序去重，
/// 且内置微信应用始终置前强制保留（规则 6，旧版 `validate` 同语义）。
pub(crate) fn normalize_local_only_apps<'a>(
    apps: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<String> = Vec::new();
    for builtin in BUILTIN_PRIVACY_APPS {
        if seen.insert((*builtin).to_string()) {
            out.push((*builtin).to_string());
        }
    }
    for app in apps {
        let cleaned = app.trim().to_lowercase();
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out
}

/// 手动几何表列定义（新库与 v1→v2 迁移共用同一份，避免两处列序漂移）。
/// 列刻意不加 `NOT NULL`（主键除外）：手工损坏行（缺字段/NULL）能留在库内，
/// 由读取层逐条拒绝而不整库打不开；正常写路径由 Rust 校验后全字段写入。
pub(crate) const MANUAL_GEOMETRY_COLUMNS: &str = "\
    app_key TEXT PRIMARY KEY, offset_x INTEGER, offset_y INTEGER, \
    width INTEGER, height INTEGER, dpi INTEGER, monitor_key TEXT";

/// 建表语句（全部在初始化事务内执行；`IF NOT EXISTS` 让开库可重复执行）。
/// `imported_profiles`/`imported_envelopes` 逐列对齐旧版表（复合主键、
/// `title_rule` 空串编码、 WITHOUT ROWID），供 M3/M4 直接读取旧缓存行。
const CREATE_TABLES_SQL: &str = "\
CREATE TABLE IF NOT EXISTS app_settings (\
    id INTEGER PRIMARY KEY CHECK (id = 1), \
    window_background TEXT NOT NULL, \
    motion_level TEXT NOT NULL, \
    auto_fit_onboarding TEXT NOT NULL DEFAULT 'unseen', \
    updated_at_ms INTEGER NOT NULL\
); \
CREATE TABLE IF NOT EXISTS tray_memory (id INTEGER PRIMARY KEY CHECK (id = 1), payload TEXT NOT NULL); \
CREATE TABLE IF NOT EXISTS hotkey_bindings (\
    action TEXT PRIMARY KEY, \
    chord TEXT NULL, \
    updated_at_ms INTEGER NOT NULL\
); \
CREATE TABLE IF NOT EXISTS privacy_apps (\
    app_id TEXT PRIMARY KEY\
); \
CREATE TABLE IF NOT EXISTS legacy_import_meta (\
    source TEXT PRIMARY KEY, \
    status TEXT NOT NULL, \
    imported_at_ms INTEGER NOT NULL, \
    imported_count INTEGER NOT NULL, \
    warning_count INTEGER NOT NULL\
); \
CREATE TABLE IF NOT EXISTS imported_profiles (\
    process_name TEXT NOT NULL, \
    class_name TEXT NOT NULL, \
    title_rule TEXT NOT NULL DEFAULT '', \
    res_w INTEGER NOT NULL, \
    res_h INTEGER NOT NULL, \
    dpi INTEGER NOT NULL, \
    source TEXT NOT NULL, \
    width INTEGER NOT NULL, \
    height INTEGER NOT NULL, \
    anchor TEXT NOT NULL, \
    score REAL, \
    updated_at REAL NOT NULL, \
    PRIMARY KEY (process_name, class_name, title_rule, res_w, res_h, dpi, source)\
) WITHOUT ROWID; \
CREATE TABLE IF NOT EXISTS imported_envelopes (\
    app_id TEXT PRIMARY KEY, \
    tiers_json TEXT NOT NULL, \
    height_rule TEXT NOT NULL, \
    source TEXT NOT NULL, \
    min_width INTEGER NOT NULL, \
    min_height INTEGER NOT NULL, \
    saturation_width INTEGER, \
    aspect_ratio REAL, \
    dpi INTEGER NOT NULL, \
    updated_at REAL NOT NULL\
);";

/// 版本守卫：高于当前版本的库直接拒绝，且必须在 WAL/建表等任何写操作之前做，
/// 否则旧二进制可能先把未来库改成本地模式或补上表结构，造成静默损坏。
pub(crate) fn check_supported_version(conn: &Connection) -> Result<u32, StoreError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let found = u32::try_from(version).unwrap_or(u32::MAX);
    if found > CURRENT_SCHEMA_VERSION {
        return Err(StoreError::UnsupportedSchemaVersion { found });
    }
    Ok(found)
}

/// 初始化连接：busy_timeout → 版本守卫 → WAL → 仅版本待升级时建表并写版本号。
///
/// `busy_timeout` 只设连接本地的忙等上限、不写库文件，所以放在版本检查之前：
/// 并发时读 `user_version` 也能等满 5 秒而非立刻报忙；守卫对未来版本库
/// 在任何写操作（WAL/建表）之前就返回，保证对该库零写入。
pub(crate) fn initialize(conn: &mut Connection) -> Result<(), StoreError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let version = check_supported_version(conn)?;
    // WAL 让单写单读不互相阻塞；内存库下该 PRAGMA 无效果但不会报错。
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    // 已是当前版本的库，表与默认行必已随版本号在同一事务里建好
    // （见 init_tables），重复开库无需再初始化，也避免无谓写事务。
    // 按版本递增，失败后从上一次已提交的版本继续。
    if version == 0 {
        init_tables(conn)?;
    } else if version < 3 {
        if version == 1 {
            migrate_1_to_2(conn)?;
        }
        migrate_2_to_3(conn)?;
    }
    Ok(())
}

/// v1→v2 增量迁移：只新增 `manual_geometry` 表并前进版本号（同一事务）。
/// 不用 `IF NOT EXISTS`：目标表已存在（半截迁移残留/同名异构表）时整事务回滚、
/// 版本号不前进，既有设置/热键/隐私数据一字不动，处置残留后可重试。
fn migrate_1_to_2(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction()?;
    tx.execute(
        &format!("CREATE TABLE manual_geometry ({MANUAL_GEOMETRY_COLUMNS})"),
        [],
    )?;
    // PRAGMA 不能用绑定参数。这里必须写 2，不能写当前版本 3，
    // 否则 v1→v2 成功而 v2→v3 失败时会留下“版本 3 但缺列”的半迁移库。
    tx.execute_batch("PRAGMA user_version = 2")?;
    tx.commit()?;
    Ok(())
}

fn migrate_2_to_3(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction()?;
    tx.execute(
        "ALTER TABLE app_settings ADD COLUMN auto_fit_onboarding TEXT NOT NULL DEFAULT 'unseen'",
        [],
    )?;
    tx.execute_batch("PRAGMA user_version = 3")?;
    tx.commit()?;
    Ok(())
}

// 值域与历史时钟（包括时钟异常时的 0）分离。主动保存默认值也算编辑。
pub(crate) const UNTOUCHED: i64 = -1;

/// 建表、写入初始默认行并置 `user_version`（同一事务，见下方 PRAGMA 处说明）。
/// 默认行全部 `INSERT OR IGNORE`，故中途失败后重跑初始化安全。
fn init_tables(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction()?;
    tx.execute_batch(CREATE_TABLES_SQL)?;
    tx.execute(
        &format!("CREATE TABLE IF NOT EXISTS manual_geometry ({MANUAL_GEOMETRY_COLUMNS})"),
        [],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO app_settings (id, window_background, motion_level, auto_fit_onboarding, updated_at_ms) \
         VALUES (1, 'mica', 'full', 'unseen', ?1)",
        rusqlite::params![UNTOUCHED],
    )?;
    let defaults = default_stored_table();
    for action in HotkeyAction::ALL {
        let chord = defaults
            .get(&action)
            .and_then(|c| *c)
            .map(|c| c.to_config_string());
        tx.execute(
            "INSERT OR IGNORE INTO hotkey_bindings (action, chord, updated_at_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![action.as_str(), chord, UNTOUCHED],
        )?;
    }
    // 隐私名单按插入顺序（rowid）读取，初始化先写内置两项保证它们置前。
    for app in BUILTIN_PRIVACY_APPS {
        tx.execute(
            "INSERT OR IGNORE INTO privacy_apps (app_id) VALUES (?1)",
            rusqlite::params![app],
        )?;
    }
    // 版本号与建表/默认行在同一事务内落盘：中途失败回滚后版本不前进，
    // 下次开库会重新初始化，不会留下“版本号已升级但表没建全”的半截库。
    // 新库在表和默认行准备好后，一次写入最新版本。
    tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION}"))?;
    tx.commit()?;
    Ok(())
}
