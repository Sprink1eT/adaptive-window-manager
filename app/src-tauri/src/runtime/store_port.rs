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
    /// 手动几何内存快照查询（#166 热路径）：无记录返回 `None`，不查库。
    fn get_manual_geometry(&self, _app_key: &str) -> Option<wm_store::ManualGeometry> {
        None
    }
    /// 保存手动几何：先落库成功才刷新内存快照（#166 语义）。
    fn put_manual_geometry(
        &self,
        _record: &wm_store::ManualGeometry,
    ) -> Result<wm_store::ManualGeometry, StoreError> {
        Err(StoreError::CorruptData {
            field: "manual_geometry_unsupported",
        })
    }
    /// 当前内存快照全量（装配种子用，不回查数据库）。
    fn list_manual_geometry(&self) -> Vec<wm_store::ManualGeometry> {
        Vec::new()
    }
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

    fn get_manual_geometry(&self, app_key: &str) -> Option<wm_store::ManualGeometry> {
        let guard = self.inner.lock().ok()?;
        guard.as_ref()?.get_manual_geometry(app_key)
    }

    fn put_manual_geometry(
        &self,
        record: &wm_store::ManualGeometry,
    ) -> Result<wm_store::ManualGeometry, StoreError> {
        let mut guard = self.inner.lock().map_err(|_| Self::closed_error())?;
        guard
            .as_mut()
            .ok_or_else(Self::closed_error)?
            .put_manual_geometry(record)
    }

    fn list_manual_geometry(&self) -> Vec<wm_store::ManualGeometry> {
        match self.inner.lock() {
            Ok(guard) => match guard.as_ref() {
                Some(store) => store.list_manual_geometry(),
                None => Vec::new(),
            },
            Err(_) => Vec::new(),
        }
    }

    fn close(&self) {
        if let Ok(mut slot) = self.inner.lock() {
            *slot = None;
        }
    }
}
