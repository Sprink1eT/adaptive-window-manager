//! 设置存储端口：生产实现包 `SettingsStore`，测试实现可注入落盘失败。

use std::sync::Mutex;

use wm_store::{SettingsStore, StoreError, StoredHotkeyTable};

/// 设置存储端口：生产实现包 `SettingsStore`，测试实现可注入落盘失败。
pub trait StorePort: Send + Sync {
    fn get_settings(&self) -> Result<wm_store::AppSettings, StoreError>;
    fn set_settings(
        &self,
        settings: wm_store::AppSettings,
    ) -> Result<wm_store::AppSettings, StoreError>;
    fn get_hotkey_bindings(&self) -> Result<StoredHotkeyTable, StoreError>;
    fn set_hotkey_bindings(
        &self,
        table: &StoredHotkeyTable,
    ) -> Result<StoredHotkeyTable, StoreError>;
    fn get_local_only_apps(&self) -> Result<Vec<String>, StoreError>;
    /// 关闭存储（退出清理）；默认空操作，文件库实现释放连接。
    fn close(&self) {}
}

/// 生产存储端口：独占一条 SQLite 连接，`close` 后全部操作报内部错误。
pub struct RealStore {
    inner: Mutex<Option<SettingsStore>>,
}

impl RealStore {
    pub fn new(store: SettingsStore) -> Self {
        Self {
            inner: Mutex::new(Some(store)),
        }
    }

    fn closed_error() -> StoreError {
        // 仅内部哨兵：上层统一映射为 internal，日志只记类别码。
        StoreError::CorruptData {
            field: "settings_store_closed_or_poisoned",
        }
    }
}

impl StorePort for RealStore {
    fn get_settings(&self) -> Result<wm_store::AppSettings, StoreError> {
        let guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_ref()
            .ok_or_else(Self::closed_error)?
            .get_settings()
    }

    fn set_settings(
        &self,
        settings: wm_store::AppSettings,
    ) -> Result<wm_store::AppSettings, StoreError> {
        let mut guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_mut()
            .ok_or_else(Self::closed_error)?
            .set_settings(settings)
    }

    fn get_hotkey_bindings(&self) -> Result<StoredHotkeyTable, StoreError> {
        let guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_ref()
            .ok_or_else(Self::closed_error)?
            .get_hotkey_bindings()
    }

    fn set_hotkey_bindings(
        &self,
        table: &StoredHotkeyTable,
    ) -> Result<StoredHotkeyTable, StoreError> {
        let mut guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_mut()
            .ok_or_else(Self::closed_error)?
            .set_hotkey_bindings(table)
    }

    fn get_local_only_apps(&self) -> Result<Vec<String>, StoreError> {
        let guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_ref()
            .ok_or_else(Self::closed_error)?
            .get_local_only_apps()
    }

    fn close(&self) {
        if let Ok(mut slot) = self.inner.lock() {
            *slot = None;
        }
    }
}
