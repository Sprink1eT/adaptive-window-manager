//! 设置存储：SQLite（rusqlite）持久化与旧版配置/库只读导入。
//!
//! 新旧文件完全不重名（新库 `adaptive-wm.db`，旧源 `settings.json` /
//! `profiles.db` 只读），支持新旧并存与回退 v0.3。所有写操作单事务落盘，
//! 热键写入前经 78 纯逻辑全表校验，脏表进不了库。

mod imported;
mod legacy_import;
mod legacy_profiles;
mod legacy_rows;
mod legacy_settings;
mod manual_geometry;
mod preview_privacy;
mod schema;
mod store;
mod tray_memory;
mod types;

pub use imported::{ImportedEnvelope, ImportedProfile};
pub use manual_geometry::ManualGeometry;
pub use preview_privacy::read_preview_exclusions;
pub use schema::{default_db_path, legacy_dir, legacy_profiles_db_path, legacy_settings_path};
pub use store::SettingsStore;
pub use tray_memory::{
    read_tray_memory_readonly, TrayChange, TrayGrant, TrayMemory, TrayMemoryError,
};
pub use types::{
    default_stored_table, AppSettings, AutoFitOnboarding, HotkeyAction, ImportStatus,
    ImportWarning, ImportWarningCode, LegacyImportReport, LegacyImportSource, LegacySourceReport,
    MotionLevel, StoreError, StoredHotkeyTable, WindowBackground, BUILTIN_PRIVACY_APPS,
    CURRENT_SCHEMA_VERSION,
};
