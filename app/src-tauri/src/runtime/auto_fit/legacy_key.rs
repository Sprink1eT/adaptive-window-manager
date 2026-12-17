//! #232 旧键迁移：商店包应用改按包应用身份成键后，把同一进程当下完整路径
//! 旧键下的手调记录迁到新键。旧键是单向哈希，只能对上「保存后未升级」的
//! 同一安装路径；已升级过的旧版记录无法可靠归属，不做猜测式迁移。

use wm_core::auto_fit_policy::{GateSnapshot, NewWindowOrigin};

use super::discover::PendingAutoFit;
use crate::runtime::demo_actions::WindowBackend;
use crate::runtime::{store_error_kind, AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 新键无记录、旧键有记录时复制一次并预热策略缓存；旧行保留不删，
    /// 便于回退旧版本。`legacy_key` 只来自观察层对同一已核实进程的当下路径。
    pub(crate) fn auto_fit_adopt_legacy_record(
        &self,
        serial: u64,
        app_key: &str,
        legacy_key: Option<&str>,
    ) {
        let Some(legacy_key) = legacy_key.filter(|legacy| *legacy != app_key) else {
            return;
        };
        if self.inner.store.get_manual_geometry(app_key).is_some() {
            return;
        }
        let Some(mut record) = self.inner.store.get_manual_geometry(legacy_key) else {
            return;
        };
        record.app_key = app_key.to_owned();
        if let Err(error) = self.inner.store.put_manual_geometry(&record) {
            self.inner.logger.log(&format!(
                "auto_fit app_key migration skipped window={serial} reason=store_failed error={}",
                store_error_kind(&error)
            ));
            return;
        }
        self.seed_auto_fit_policy_records(std::slice::from_ref(&record));
        self.inner
            .logger
            .log(&format!("auto_fit app_key migrated window={serial}"));
    }

    /// 观察到新窗：先按需迁移旧路径记录，再走发现期判定（`times` 为出现与核实时刻）。
    #[allow(clippy::too_many_arguments)]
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
        // 先验新窗生命周期资格：恢复水位前的迟到 CREATE 不得产生迁移副作用，
        // 否则新键落库后，之后合格的首窗会因新键已存在而跳过迁移。
        if !self.auto_fit_new_window_eligible(source_generation, times.0) {
            self.audit_skip(gate.window_id.raw(), times.0, "stale_observation_source");
            return None;
        }
        if let Some(key) = app_key_text.as_deref() {
            self.auto_fit_adopt_legacy_record(gate.window_id.raw(), key, legacy_key);
        }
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
