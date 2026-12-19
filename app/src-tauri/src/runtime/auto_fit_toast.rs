//! M3a 提示会话纯逻辑（#170）：开关/暂停快照、提示相位机、墓碑索引与
//! 契约检查顺序 ①–⑪ 的后端一侧（鉴权 ① 与形状 ② 在命令层先行）。
//!
//! 本模块不碰 Tauri/Win32，时刻由调用方注入便于单测；「何时发事件、
//! 何时托管隐藏窗」通过 `ToastEffects` 回交运行时集成层执行。
//! 判序只用 (toastSeq, revision)，绝不用毫秒时刻。

use std::collections::HashMap;

use crate::ipc::auto_fit::{
    failure_category_for_reason_code, AutoFitSnapshot, AutoFitToastPhase, AutoFitToastSnapshot,
    FittedSize, UndoAutoFitToastResponse, UndoAutoFitToastResult, AUTO_FIT_INITIAL_TIMEOUT_MS,
};
use crate::ipc::error::CONTRACT_VERSION;

use super::auto_fit_toast_surface::{
    ToastHideBlocker, ToastHideFallback, ToastSurface, ToastWatermark,
};

/// 一次状态推进要求集成层执行的副作用：定向事件与托管隐藏。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct ToastEffects {
    /// 按序定向发射给 auto-fit-toast 的提示快照。
    pub emits: Vec<AutoFitToastSnapshot>,
    /// 在途报告于恢复收尾再次判为 hidden，主线程仍需复核。
    pub(super) confirmed_empty: Option<ToastWatermark>,
    pub(super) confirmed_empty_epoch: Option<String>,
    pub(super) fallback: Option<ToastHideFallback>,
}

/// 墓碑记录：线缆快照 + 绑定的已提交组序号（只撤绑定组，不跨线）。
#[derive(Clone, Debug)]
pub(crate) struct ToastRecord {
    pub(crate) snapshot: AutoFitToastSnapshot,
    pub(crate) bound_group: u64,
}

/// 绑定撤销第 ⑪ 步的二段结果：先在服务内完成检查与接受推进，
/// 集成层据 Execute 指向的提示执行恢复全程，再回 finish 收尾。
// 提示快照新增三个可选字段后变大；这两个枚举只在单次命令内短暂存在，装箱会牵动全部调用点，不值得。
#[allow(clippy::large_enum_variant)]
pub(crate) enum BoundUndoBegin {
    Execute { toast_id: String },
    Done(UndoAutoFitToastResponse),
}

/// 检查 ③④⑤（会话/墓碑查找/令牌）的出口：Proceed 带 toast_id，
/// Reject 带应回带的快照（None 表示不回带，如错会话/未知轮）。
#[allow(clippy::large_enum_variant)]
pub(crate) enum BindingCheck {
    Proceed(String),
    Reject(Option<AutoFitToastSnapshot>),
}

/// M3a 会话服务：一个后端进程生命周期内唯一（sessionId 不复用）。
pub(crate) struct AutoFitToastService {
    pub(super) session_id: String,
    pub(super) surface: ToastSurface,
    switch_enabled: bool,
    /// 有效暂停（已按 has_pauseable_feature 折叠，调用方喂入）。
    paused: bool,
    state_version: u64,
    changed_at_ms: u64,
    next_seq: u64,
    pub(crate) records: HashMap<String, ToastRecord>,
    pub(crate) latest_id: Option<String>,
}

impl AutoFitToastService {
    pub(crate) fn new(session_id: String, now_ms: u64) -> Self {
        Self {
            session_id,
            surface: ToastSurface::default(),
            switch_enabled: false,
            paused: false,
            state_version: 1,
            changed_at_ms: now_ms,
            next_seq: 0,
            records: HashMap::new(),
            latest_id: None,
        }
    }

    /// 当前开关快照（effectiveEnabled 恒为 switch && !paused 派生）。
    pub(crate) fn snapshot(&self) -> AutoFitSnapshot {
        AutoFitSnapshot {
            contract_version: CONTRACT_VERSION.to_owned(),
            session_id: self.session_id.clone(),
            switch_enabled: self.switch_enabled,
            paused: self.paused,
            effective_enabled: self.switch_enabled && !self.paused,
            state_version: self.state_version,
            changed_at_ms: self.changed_at_ms,
        }
    }

    /// 开关切换：值真变才 +版本（幂等重复不发伪变化）。
    pub(crate) fn set_switch(&mut self, enabled: bool, now_ms: u64) -> bool {
        if self.switch_enabled == enabled {
            return false;
        }
        self.switch_enabled = enabled;
        self.bump_state(now_ms);
        true
    }

    /// 有效暂停变化：值真变才 +版本。
    pub(crate) fn set_paused(&mut self, paused: bool, now_ms: u64) -> bool {
        if self.paused == paused {
            return false;
        }
        self.paused = paused;
        self.bump_state(now_ms);
        true
    }

    fn bump_state(&mut self, now_ms: u64) {
        self.state_version = self.state_version.saturating_add(1);
        self.changed_at_ms = now_ms;
    }

    /// 签发新一轮提示：旧 shown 先推 superseded 入墓碑，新轮 revision=1。
    pub(crate) fn issue(
        &mut self,
        bound_group: u64,
        affected_count: u64,
        fitted_size: Option<FittedSize>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> AutoFitToastSnapshot {
        self.supersede_latest_shown(now_ms, effects);
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        let toast_id = format!("toast-{seq}");
        let snapshot = AutoFitToastSnapshot {
            contract_version: CONTRACT_VERSION.to_owned(),
            session_id: self.session_id.clone(),
            toast_id: toast_id.clone(),
            toast_seq: seq,
            undo_token: format!("undo-token-{toast_id}"),
            revision: 1,
            phase: AutoFitToastPhase::Shown,
            held: false,
            issued_at_ms: now_ms,
            expires_at_ms: Some(now_ms + AUTO_FIT_INITIAL_TIMEOUT_MS),
            affected_count: affected_count.max(1),
            changed_at_ms: now_ms,
            fitted_size,
            failure_category: None,
            hold: None,
            lifetime_ms: Some(AUTO_FIT_INITIAL_TIMEOUT_MS),
            dismissed: None,
        };
        effects.emits.push(snapshot.clone());
        self.records.insert(
            toast_id.clone(),
            ToastRecord {
                snapshot,
                bound_group,
            },
        );
        self.latest_id = Some(toast_id);
        self.arm_toast_hide_fallback(now_ms, effects);
        self.latest().expect("刚签发必有最新轮")
    }

    /// 最新一轮快照（签发过含终态墓碑；从未签发为 None）。
    pub(crate) fn latest(&self) -> Option<AutoFitToastSnapshot> {
        let id = self.latest_id.as_ref()?;
        self.records.get(id).map(|record| record.snapshot.clone())
    }

    /// 同锁快照：最新水位与仍可展示的失败记录来自同一次读取。
    pub(crate) fn reconnect_snapshot(
        &self,
        requested_epoch: Option<&str>,
    ) -> crate::ipc::auto_fit::GetAutoFitToastStateResponse {
        let mut retained_failures: Vec<_> = self
            .records
            .values()
            .filter_map(|record| {
                let snapshot = &record.snapshot;
                (snapshot.phase == AutoFitToastPhase::UndoFailed
                    && snapshot.dismissed != Some(true))
                .then(|| snapshot.clone())
            })
            .collect();
        retained_failures.sort_by_key(|snapshot| snapshot.toast_seq);
        crate::ipc::auto_fit::GetAutoFitToastStateResponse {
            toast: self.latest(),
            retained_failures: Some(retained_failures),
            surface_epoch: if requested_epoch.is_some()
                && requested_epoch == self.current_surface_epoch().as_deref()
            {
                self.current_surface_epoch()
            } else {
                None
            },
        }
    }

    /// 到期推进：最新 shown 且时钟达截止 → expired(+修订) 并要求托管隐藏。
    /// 返回是否真推进（前端本地计时只隐藏、不推进相位，后端才是裁决者）。
    pub(crate) fn expire_if_due(&mut self, now_ms: u64, effects: &mut ToastEffects) -> bool {
        let Some(id) = self.latest_id.clone() else {
            return false;
        };
        let Some(record) = self.records.get(&id) else {
            return false;
        };
        let due = record.snapshot.phase == AutoFitToastPhase::Shown
            && record
                .snapshot
                .expires_at_ms
                .is_some_and(|expires| now_ms >= expires);
        if !due {
            return false;
        }
        self.transition(&id, AutoFitToastPhase::Expired, now_ms, effects);
        self.arm_toast_hide_fallback(now_ms, effects);
        true
    }

    /// 非提示路径新提交后：绑定组不再最新则旧 shown 推 superseded。
    /// 检查 ③④⑤：错会话/未知轮不回带；令牌不合回带当前快照且先于相位判定。
    pub(crate) fn check_binding(
        &self,
        session_id: &str,
        toast_id: &str,
        undo_token: &str,
    ) -> BindingCheck {
        if session_id != self.session_id {
            return BindingCheck::Reject(None);
        }
        let Some(record) = self.records.get(toast_id) else {
            return BindingCheck::Reject(None);
        };
        if record.snapshot.undo_token != undo_token {
            return BindingCheck::Reject(Some(record.snapshot.clone()));
        }
        BindingCheck::Proceed(toast_id.to_owned())
    }

    pub(crate) fn record(&self, toast_id: &str) -> &ToastRecord {
        self.records
            .get(toast_id)
            .expect("检查通过的 toastId 必在墓碑表")
    }

    /// 相位推进（唯一入口）：+修订、落 changedAt、清 held 与 hold（非 shown 必不 held）、
    /// 清失败分类（转入 undo_failed 时由调用方紧接着写入），并发射快照事件。
    pub(crate) fn transition(
        &mut self,
        toast_id: &str,
        phase: AutoFitToastPhase,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.phase = phase;
        record.snapshot.revision = record.snapshot.revision.saturating_add(1);
        record.snapshot.changed_at_ms = now_ms;
        if phase != AutoFitToastPhase::Shown {
            record.snapshot.held = false;
            record.snapshot.hold = None;
        }
        if phase != AutoFitToastPhase::UndoFailed {
            record.snapshot.failure_category = None;
        }
        effects.emits.push(record.snapshot.clone());
    }

    fn supersede_latest_shown(&mut self, now_ms: u64, effects: &mut ToastEffects) {
        let Some(snapshot) = self.latest() else {
            return;
        };
        if snapshot.phase == AutoFitToastPhase::Shown {
            let id = snapshot.toast_id.clone();
            self.transition(&id, AutoFitToastPhase::Superseded, now_ms, effects);
        }
    }

    pub(crate) fn shown_id_for_group(&self, group: Option<u64>) -> Option<String> {
        let id = self.latest_id.as_deref()?;
        let record = self.record(id);
        (record.snapshot.phase == AutoFitToastPhase::Shown && Some(record.bound_group) == group)
            .then(|| id.to_owned())
    }

    pub(crate) fn failed_id_for_group(&self, group: Option<u64>) -> Option<String> {
        let group = group?;
        self.records.values().find_map(|record| {
            (record.bound_group == group && record.snapshot.phase == AutoFitToastPhase::UndoFailed)
                .then(|| record.snapshot.toast_id.clone())
        })
    }

    /// consumed → undo_failed：置空截止、写脱敏分类（修订再 +1）。
    pub(crate) fn enter_undo_failed(
        &mut self,
        toast_id: &str,
        reason_code: Option<&str>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        self.block_toast_surface_hide(toast_id, ToastHideBlocker::UndoFailed);
        self.transition(toast_id, AutoFitToastPhase::UndoFailed, now_ms, effects);
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.expires_at_ms = None;
        // 契约：undo_failed 不带 lifetimeMs（失败卡没有倒计时）。
        record.snapshot.lifetime_ms = None;
        record.snapshot.failure_category = Some(failure_category_for_reason_code(reason_code));
        let snapshot = record.snapshot.clone();
        if let Some(last) = effects.emits.last_mut() {
            *last = snapshot;
        }
        self.arm_failed_toast_lease(now_ms, effects);
    }

    /// undo_failed 再失败：保留态内刷新分类并 +修订（不经 consumed）。
    /// 已被用户关闭的失败卡保持 dismissed，不重新占用提示面。
    pub(crate) fn refresh_failure(
        &mut self,
        toast_id: &str,
        reason_code: Option<&str>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.revision = record.snapshot.revision.saturating_add(1);
        record.snapshot.changed_at_ms = now_ms;
        record.snapshot.failure_category = Some(failure_category_for_reason_code(reason_code));
        effects.emits.push(record.snapshot.clone());
        self.restore_failed_surface_block(toast_id, now_ms, effects);
    }

    /// undo_failed → closed：去分类、恢复数值截止（max(now, issued+1)）、+修订并要求隐藏；
    /// dismissed 若已为 true 则保留（transition 不触碰它）。
    pub(crate) fn close_failed(&mut self, toast_id: &str, now_ms: u64, effects: &mut ToastEffects) {
        self.transition(toast_id, AutoFitToastPhase::Closed, now_ms, effects);
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.expires_at_ms = Some(now_ms.max(record.snapshot.issued_at_ms + 1));
        record.snapshot.failure_category = None;
        if let Some(last) = effects.emits.last_mut() {
            *last = record.snapshot.clone();
        }
        self.unblock_toast_surface_hide(toast_id, now_ms, effects);
    }
}
pub(crate) fn stale_with(snapshot: AutoFitToastSnapshot) -> UndoAutoFitToastResponse {
    UndoAutoFitToastResponse {
        result: UndoAutoFitToastResult::StaleState,
        toast: Some(snapshot),
    }
}

/// 会话标识：进程内唯一（时刻 + PID + 发号器），跨会话不复用、不可比。
pub(crate) fn new_auto_fit_session_id(now_ms: u64, process_id: u32, counter: u64) -> String {
    format!("session-{now_ms}-{process_id}-{counter}")
}
