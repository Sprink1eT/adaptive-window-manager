//! #232 旧键迁移：商店包应用改按包应用身份成键后，把同一进程当下完整路径
//! 旧键下的手调记录迁到新键。旧键是单向哈希，只能对上「保存后未升级」的
//! 同一安装路径；已升级过的旧版记录无法可靠归属，不做猜测式迁移。

use wm_core::auto_fit_policy::{GateSnapshot, NewWindowOrigin};

use super::discover::PendingAutoFit;
use crate::runtime::demo_actions::WindowBackend;
use crate::runtime::{store_error_kind, AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 新键无记录、旧键有记录时复制一次；旧行保留不删，便于回退旧版本。
    /// `legacy_key` 只来自观察层对同一已核实进程的当下路径。
    /// 返回迁移到的记录；预热缓存与成功日志由调用方在释放串行锁后完成。
    fn auto_fit_copy_legacy_record(
        &self,
        serial: u64,
        app_key: &str,
        legacy_key: Option<&str>,
    ) -> Option<wm_store::ManualGeometry> {
        let legacy_key = legacy_key.filter(|legacy| *legacy != app_key)?;
        if self.inner.store.get_manual_geometry(app_key).is_some() {
            return None;
        }
        let mut record = self.inner.store.get_manual_geometry(legacy_key)?;
        record.app_key = app_key.to_owned();
        if let Err(error) = self.inner.store.put_manual_geometry(&record) {
            self.inner.logger.log(&format!(
                "auto_fit app_key migration skipped window={serial} reason=store_failed error={}",
                store_error_kind(&error)
            ));
            return None;
        }
        Some(record)
    }

    /// 无资格检查的迁移（单元测试直调）：复制后预热策略缓存并记日志。
    #[cfg(test)]
    pub(crate) fn auto_fit_adopt_legacy_record(
        &self,
        serial: u64,
        app_key: &str,
        legacy_key: Option<&str>,
    ) {
        self.finish_legacy_adoption(
            serial,
            self.auto_fit_copy_legacy_record(serial, app_key, legacy_key),
        );
    }

    fn finish_legacy_adoption(&self, serial: u64, record: Option<wm_store::ManualGeometry>) {
        if let Some(record) = record {
            self.seed_auto_fit_policy_records(std::slice::from_ref(&record));
            self.inner
                .logger
                .log(&format!("auto_fit app_key migrated window={serial}"));
        }
    }

    /// 观察到新窗：先按需迁移旧路径记录，再走发现期判定（`times` 为出现与核实时刻）。
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn auto_fit_discover_observed(
        &self,
        source_generation: u64,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        times: (u64, u64),
        identity: B::Identity,
        app_key_text: Option<String>,
        legacy_key: Option<&str>,
    ) -> Option<PendingAutoFit<B>> {
        self.auto_fit_discover_observed_with_state(
            source_generation,
            gate,
            origin,
            None,
            times,
            identity,
            app_key_text,
            legacy_key,
        )
    }

    /// 带显示态快照的观察发现入口（001-A 首次摆放用于提前拦截最大化/最小化新窗）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_discover_observed_with_state(
        &self,
        source_generation: u64,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        display_state: Option<wm_core::auto_fit_policy::DisplayState>,
        times: (u64, u64),
        identity: B::Identity,
        app_key_text: Option<String>,
        legacy_key: Option<&str>,
    ) -> Option<PendingAutoFit<B>> {
        // 001-A 首次摆放为互斥模式：不迁移旧路径记录，也不回退旧尺寸恢复。
        if self.is_first_placement_enabled() {
            return self.discover_first_placement_from_source(
                source_generation,
                gate,
                origin,
                display_state,
                times.0,
                times.1,
                identity,
                app_key_text,
            );
        }
        // 代次与恢复水位的资格检查和旧键落库同处迁移/水位串行锁内（见
        // `with_eligible_since_resume`）：迟到 CREATE 不得产生迁移副作用，
        // 暂停/恢复也不能插在检查与落库之间；该锁不归主线程获取，落库遇
        // 数据库忙等也不拖住托盘。观察分发已持 lifecycle 锁，此处代次不会变。
        let serial = gate.window_id.raw();
        let migrated = if self.auto_fit_switch().1 == source_generation {
            self.with_eligible_since_resume(times.0, || {
                app_key_text
                    .as_deref()
                    .and_then(|key| self.auto_fit_copy_legacy_record(serial, key, legacy_key))
            })
        } else {
            None
        };
        let Some(migrated) = migrated else {
            self.audit_skip(serial, times.0, "stale_observation_source");
            return None;
        };
        self.finish_legacy_adoption(serial, migrated);
        self.auto_fit_discover_from_source(
            source_generation,
            gate,
            origin,
            times.0,
            times.1,
            identity,
            app_key_text,
        )
    }
}
