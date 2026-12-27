//! `SettingsStore`：设置、热键表与隐私名单的读写。
//!
//! 热键的写入边界刻意收紧：类型化组合先查持久化资格，再转 78 的
//! `BindingTable` 做全表冲突检测，全过才进单事务落规范化字符串。
//! 数据错误在落盘之前被挡住，脏表永远进不了库。

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::RwLock;

use rusqlite::{params, Connection, OptionalExtension};
use wm_core::hotkey::{find_conflicts, BindingTable, HotkeyCombo, RESERVED_COMBOS};

use crate::imported::{ImportedEnvelope, ImportedProfile};
use crate::schema::{initialize, normalize_local_only_apps, now_ms};
use crate::types::{
    default_stored_table, AppSettings, AutoFitOnboarding, HotkeyAction, MotionLevel, StoreError,
    StoredHotkeyTable, WindowBackground,
};

/// 设置存储（独立 SQLite 库）。连接在事务间复用，方法以 `&mut self` 表达写语义。
/// 手动几何快照在开库时预加载到内存，热路径只读快照不查库（见 `manual_geometry` 模块）。
pub struct SettingsStore {
    pub(crate) conn: Connection,
    pub(crate) legacy_privacy_pending: bool,
    pub(crate) manual_cache: RwLock<crate::manual_geometry::ManualGeometryCache>,
}

impl SettingsStore {
    /// 打开（或新建）指定路径的库：建父目录、设 WAL/busy_timeout、校验版本、初始化默认行。
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut conn = Connection::open(path)?;
        initialize(&mut conn)?;
        let store = Self {
            conn,
            legacy_privacy_pending: false,
            manual_cache: RwLock::new(HashMap::new()),
        };
        store.preload_manual_geometry()?;
        Ok(store)
    }

    /// 内存库（单测用）：结构与默认行与文件库一致，只是重启即丢。
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let mut conn = Connection::open_in_memory()?;
        initialize(&mut conn)?;
        let store = Self {
            conn,
            legacy_privacy_pending: false,
            manual_cache: RwLock::new(HashMap::new()),
        };
        store.preload_manual_geometry()?;
        Ok(store)
    }

    /// 读当前设置。无行时返回默认（`mica`/`full`，对齐 77 样例）。
    pub fn get_settings(&self) -> Result<AppSettings, StoreError> {
        Self::read_settings(&self.conn)
    }

    fn read_settings(conn: &Connection) -> Result<AppSettings, StoreError> {
        let row = conn
            .query_row(
                "SELECT window_background, motion_level, auto_fit_onboarding FROM app_settings WHERE id = 1",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
            )
            .optional()?;
        let Some((background, motion, onboarding)) = row else {
            return Ok(AppSettings::default());
        };
        Ok(AppSettings {
            window_background: WindowBackground::from_str(&background).ok_or(
                StoreError::CorruptData {
                    field: "app_settings.window_background",
                },
            )?,
            motion_level: MotionLevel::from_str(&motion).ok_or(StoreError::CorruptData {
                field: "app_settings.motion_level",
            })?,
            auto_fit_onboarding: AutoFitOnboarding::parse(&onboarding).ok_or(
                StoreError::CorruptData {
                    field: "app_settings.auto_fit_onboarding",
                },
            )?,
        })
    }

    /// 写整份设置（单事务 upsert）后回读返回，保证调用方拿到的是落盘事实。
    pub fn set_settings(&mut self, settings: AppSettings) -> Result<AppSettings, StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO app_settings (id, window_background, motion_level, auto_fit_onboarding, updated_at_ms) \
             VALUES (1, ?1, ?2, ?3, ?4) \
             ON CONFLICT (id) DO UPDATE SET \
                 window_background = excluded.window_background, \
                 motion_level = excluded.motion_level, \
                 auto_fit_onboarding = excluded.auto_fit_onboarding, \
                 updated_at_ms = excluded.updated_at_ms",
            params![
                settings.window_background.as_str(),
                settings.motion_level.as_str(),
                settings.auto_fit_onboarding.as_str(),
                now_ms()
            ],
        )?;
        // 首次启用依赖读回的真实选择，写入和核对必须可以一起回滚。
        let saved = Self::read_settings(&tx)?;
        if saved != settings {
            return Err(StoreError::CorruptData {
                field: "app_settings",
            });
        }
        tx.commit()?;
        Ok(saved)
    }

    /// 读热键表（整表十行）：库内尚无任何行时返回默认表；
    /// 已显式保存的 `chord = NULL` 读回 `None` 并持久保持（修复旧版解绑复活缺陷）。
    pub fn get_hotkey_bindings(&self) -> Result<StoredHotkeyTable, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT action, chord FROM hotkey_bindings ORDER BY rowid")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        if rows.is_empty() {
            return Ok(default_stored_table());
        }
        let mut table: StoredHotkeyTable =
            HotkeyAction::ALL.into_iter().map(|a| (a, None)).collect();
        for (action_text, chord_text) in rows {
            let action = HotkeyAction::from_str(&action_text).ok_or(StoreError::CorruptData {
                field: "hotkey_bindings.action",
            })?;
            let chord = match chord_text {
                None => None,
                Some(text) => Some(HotkeyCombo::parse_persistent(&text).map_err(|_| {
                    StoreError::CorruptData {
                        field: "hotkey_bindings.chord",
                    }
                })?),
            };
            table.insert(action, chord);
        }
        Ok(table)
    }

    /// 写整张热键表：缺失动作视为解绑；校验全过才单事务更新十行并回读，
    /// 任一违例（非持久化/重复/保留键）整批拒绝、库内零改动。
    pub fn set_hotkey_bindings(
        &mut self,
        table: &StoredHotkeyTable,
    ) -> Result<StoredHotkeyTable, StoreError> {
        validate_hotkey_table(table)?;
        let now = now_ms();
        let tx = self.conn.transaction()?;
        for action in HotkeyAction::ALL {
            let chord = table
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
        tx.commit()?;
        self.get_hotkey_bindings()
    }

    // 旧设置暂时不可读时，不能将残缺名单交给自动适配、编组，也不能用它覆盖现值。
    fn check_privacy_ready(&self) -> Result<(), StoreError> {
        if self.legacy_privacy_pending {
            return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock).into());
        }
        Ok(())
    }

    /// 读隐私（仅本地）应用名单：内置微信始终置前强制保留（规则 6）。
    pub fn get_local_only_apps(&self) -> Result<Vec<String>, StoreError> {
        self.check_privacy_ready()?;
        let mut stmt = self
            .conn
            .prepare("SELECT app_id FROM privacy_apps ORDER BY rowid")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        Ok(normalize_local_only_apps(rows.iter().map(String::as_str)))
    }

    /// 写隐私名单：去空白/小写/保序去重后整表替换（单事务），回读返回。
    /// 即使传空列表，内置 `wechat.exe`/`weixin.exe` 仍强制保留。
    pub fn set_local_only_apps(&mut self, apps: &[String]) -> Result<Vec<String>, StoreError> {
        self.check_privacy_ready()?;
        let normalized = normalize_local_only_apps(apps.iter().map(String::as_str));
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM privacy_apps", [])?;
        for app in &normalized {
            tx.execute(
                "INSERT INTO privacy_apps (app_id) VALUES (?1)",
                params![app],
            )?;
        }
        tx.commit()?;
        self.get_local_only_apps()
    }

    /// 列出已导入的尺寸配置（按旧表复合主键序）。
    pub fn list_imported_profiles(&self) -> Result<Vec<ImportedProfile>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT process_name, class_name, title_rule, res_w, res_h, dpi, \
                    source, width, height, anchor, score, updated_at \
             FROM imported_profiles \
             ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let title_rule: String = row.get(2)?;
                Ok(ImportedProfile {
                    process_name: row.get(0)?,
                    class_name: row.get(1)?,
                    // 旧版用空串编码“不按标题细分”，读时还原为 None。
                    title_rule: if title_rule.is_empty() {
                        None
                    } else {
                        Some(title_rule)
                    },
                    res_w: row.get(3)?,
                    res_h: row.get(4)?,
                    dpi: row.get(5)?,
                    source: row.get(6)?,
                    width: row.get(7)?,
                    height: row.get(8)?,
                    anchor: row.get(9)?,
                    score: row.get(10)?,
                    updated_at: row.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 列出已导入的尺寸包络（按 `app_id` 序）。
    pub fn list_imported_envelopes(&self) -> Result<Vec<ImportedEnvelope>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT app_id, tiers_json, height_rule, source, min_width, min_height, \
                    saturation_width, aspect_ratio, dpi, updated_at \
             FROM imported_envelopes ORDER BY app_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ImportedEnvelope {
                    app_id: row.get(0)?,
                    tiers_json: row.get(1)?,
                    height_rule: row.get(2)?,
                    source: row.get(3)?,
                    min_width: row.get(4)?,
                    min_height: row.get(5)?,
                    saturation_width: row.get(6)?,
                    aspect_ratio: row.get(7)?,
                    dpi: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

/// 全表校验（先持久化资格，后 78 的全表冲突检测）：返回可落库的 78 绑定表。
/// 顺序对应契约直觉：先指出“这条弦本身不能存”（如仅 Shift），再指出表内冲突。
fn validate_hotkey_table(table: &StoredHotkeyTable) -> Result<BindingTable, StoreError> {
    for action in HotkeyAction::ALL {
        if let Some(combo) = table.get(&action).and_then(|c| *c) {
            if !combo.is_persistent() {
                return Err(StoreError::HotkeyNotPersistent {
                    action,
                    chord: combo,
                });
            }
        }
    }
    let bindings: BindingTable = table
        .iter()
        .filter_map(|(action, chord)| chord.map(|c| (action.as_str().to_string(), c)))
        .collect();
    let report = find_conflicts(&bindings, RESERVED_COMBOS);
    if !report.internal_duplicates.is_empty() {
        return Err(StoreError::HotkeyConflict {
            groups: report.internal_duplicates,
        });
    }
    if !report.reserved.is_empty() {
        return Err(StoreError::HotkeyReserved {
            hits: report.reserved,
        });
    }
    Ok(bindings)
}
