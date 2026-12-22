//! 写前复核与写入（#168 返修）：探针 + 等待期交互 + 显示器换算 + 指纹
//! 全过后才登记撤销并标记自写保护、调用不还原写入；跳过路径零标记、
//! 零写入（P1-2），未变化不发射撤销事件（S-1）。

use wm_core::auto_fit_policy::{
    AdjustPermission, DisplayState, ElevationState, GateSnapshot, IdentityState, InteractionState,
    PreWriteDecision, PreWriteObservation, PrivacyState, WaitInteractionState, WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_store::ManualGeometry;

use super::discover::PendingAutoFit;
use super::{convert_record, fingerprint, AutoFitAuditRecord, SHOW_CMD_NORMAL};
use crate::runtime::demo_actions::WindowBackend;
use crate::runtime::logging::{format_rect, sanitize_code};
use crate::runtime::{AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 写前入撤销待决组并登记原快照；失败记日志返回 `None`（绝不裸写）。
    fn auto_fit_begin_pending(
        &self,
        identity: &B::Identity,
        snapshot: &B::Snapshot,
        serial: u64,
    ) -> Option<(wm_core::undo_history::Token, String)> {
        let mut undo = self.lock_undo();
        let token = match undo.begin() {
            Ok(t) => t,
            Err(_) => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason=undo_busy"
                ));
                return None;
            }
        };
        match undo.record(&token, identity.clone(), snapshot.clone()) {
            Ok(id) => Some((token, id)),
            Err(_) => {
                let _ = undo.finish_fit(&token, identity, false);
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason=undo_record_failed"
                ));
                None
            }
        }
    }

    /// 写前探针现查全套门禁并组装新门禁；隐私名单读取失败强制隐私不明（P1-1）。
    fn auto_fit_probe_gate(
        &self,
        identity: &B::Identity,
        original: GateSnapshot,
        serial: u64,
        local_only: Vec<String>,
        privacy_failed: bool,
    ) -> (GateSnapshot, Option<DisplayState>) {
        match self.inner.windows.probe_auto_fit(identity, &local_only) {
            Ok(probe) => {
                let mut gate = GateSnapshot {
                    app_id: probe.app_id,
                    window_id: original.window_id,
                    window_generation: original.window_generation,
                    identity: IdentityState::Verified,
                    validity: WindowValidity::Valid,
                    privacy: PrivacyState::NotPrivate,
                    elevation: ElevationState::NotElevated,
                    permission: AdjustPermission::Allowed,
                    interaction: InteractionState::Idle,
                };
                if privacy_failed {
                    gate.privacy = PrivacyState::Unknown;
                }
                (gate, Some(probe.display_state))
            }
            Err(error) => {
                self.inner.logger.log(&format!(
                    "auto_fit probe skipped window={serial} reason={}",
                    sanitize_code(&error.reason_code)
                ));
                if let Some(diag) = &error.interaction {
                    self.inner.logger.log(&format!(
                        "auto_fit probe interaction window={serial} detail={} complete={} gui_present={} in_move_size={} focused={} caret_visible={} last_input_age_ms={} typing_idle_ms={}",
                        sanitize_code(diag.detail_code),
                        diag.signals_complete,
                        diag.gui_present,
                        format_opt_bool(diag.in_move_size),
                        format_opt_bool(diag.focused),
                        format_opt_bool(diag.caret_visible),
                        format_opt_u32(diag.last_input_age_ms),
                        diag.typing_idle_ms
                    ));
                }
                let gate = apply_probe_failure(original, &error.reason_code, privacy_failed);
                (gate, None)
            }
        }
    }

    /// 写前复核并写入（候选由 `verify_before_write` 一次性消费）。
    #[cfg(test)]
    pub(crate) fn auto_fit_prewrite(
        &self,
        pending: PendingAutoFit<B>,
        wait_interaction: WaitInteractionState,
    ) {
        self.auto_fit_prewrite_with(pending, || wait_interaction);
    }

    /// 等待期覆盖注入延迟和探针，最后只向原代观察器查询输入。
    #[cfg(test)]
    pub(crate) fn auto_fit_prewrite_with(
        &self,
        pending: PendingAutoFit<B>,
        wait: impl Fn() -> WaitInteractionState,
    ) {
        self.auto_fit_prewrite_checked(pending, &wait, |identity| {
            (wait() == WaitInteractionState::NoInteraction
                && self.inner.windows.mark_programmatic_identity(identity))
            .then_some(|_: bool| {})
        });
    }

    pub(crate) fn auto_fit_prewrite_checked<F: FnOnce(bool)>(
        &self,
        pending: PendingAutoFit<B>,
        wait: impl FnOnce() -> WaitInteractionState,
        mark_if_idle: impl FnOnce(&B::Identity) -> Option<F>,
    ) {
        self.auto_fit_prewrite_inner(pending, wait, mark_if_idle, None);
    }

    pub(in crate::runtime) fn auto_fit_prewrite_inner<F: FnOnce(bool)>(
        &self,
        pending: PendingAutoFit<B>,
        wait: impl FnOnce() -> WaitInteractionState,
        mark_if_idle: impl FnOnce(&B::Identity) -> Option<F>,
        placement: Option<PlacementCheck<'_, B>>,
    ) {
        let serial = pending.gate.window_id.raw();
        let appeared_at_ms = pending.appeared_at_ms;
        // 等待期冲突注入（仅验收装配非零；生产恒 0，见观察生命周期）。
        let delay_ms = match self.inner.auto_fit.prewrite_delay_ms.lock() {
            Ok(g) => *g,
            Err(poisoned) => *poisoned.into_inner(),
        };
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        // 隐私名单 Fail-Closed（P1-1）：读取失败 → 门禁隐私不明，策略跳过；
        // 名单只读一次并复用，探针与门禁口径一致。
        let local_only_result = self.auto_fit_local_only();
        let privacy_failed = local_only_result.is_none();
        let (fresh_gate, probe_display) = self.auto_fit_probe_gate(
            &pending.identity,
            pending.gate,
            serial,
            local_only_result.unwrap_or_default(),
            privacy_failed,
        );
        let record_now = placement
            .is_none()
            .then(|| {
                pending
                    .app_key_text
                    .as_deref()
                    .and_then(|key| self.inner.store.get_manual_geometry(key))
            })
            .flatten();
        let converted = if placement.is_some() {
            Ok(pending.candidate.target_rect())
        } else {
            convert_record(
                record_now.as_ref(),
                &self.inner.windows.enumerate_monitors(),
            )
        };
        // 代次复核至写入结束与开关切换互斥。
        let _guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (effective, generation) = self.auto_fit_switch();
        let effective = effective && self.eligible_since_resume(appeared_at_ms);
        let wait_interaction = if effective && pending.source_generation == generation {
            wait()
        } else {
            WaitInteractionState::Unknown
        };
        let decision = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            policy.verify_before_write(
                pending.candidate,
                PreWriteObservation {
                    gate: fresh_gate,
                    wait_interaction,
                    switch_enabled: effective,
                    switch_generation: generation,
                    now_ms: self.inner.windows.tick_ms(),
                },
            )
        };
        match decision {
            PreWriteDecision::Skip { reason } => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason={}",
                    reason.code()
                ));
                self.audit_skip(serial, appeared_at_ms, reason.code());
            }
            PreWriteDecision::Approved { .. } => {
                self.auto_fit_write_approved(
                    WriteApprovedCtx {
                        serial,
                        appeared_at_ms,
                        identity: &pending.identity,
                        record_now: &record_now,
                        converted,
                        probe_display,
                        discovered_fingerprint: &pending.record_fingerprint,
                        placement,
                    },
                    mark_if_idle,
                );
            }
        }
    }

    /// 复核全过后的写入段：指纹/普通态/快照核验 → 撤销登记 → 标记 → 写 → 收尾。
    fn auto_fit_write_approved<F: FnOnce(bool)>(
        &self,
        ctx: WriteApprovedCtx<'_, B>,
        mark_if_idle: impl FnOnce(&B::Identity) -> Option<F>,
    ) {
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={} reason={reason}",
                ctx.serial
            ));
            self.audit_skip(ctx.serial, ctx.appeared_at_ms, reason);
        };
        // 存储记录在发现后被改写则放弃（与策略修订双重防线）。
        if ctx.placement.is_none()
            && ctx.record_now.as_ref().map(fingerprint) != *ctx.discovered_fingerprint
        {
            return skip("cache_changed");
        }
        let target = match ctx.converted {
            Ok(rect) => rect,
            Err(code) => return skip(code),
        };
        // 非普通态绝不走 SW_RESTORE：最大化/最小化在探针层已可判，直接跳过。
        if ctx.probe_display != Some(DisplayState::Normal) {
            return skip("non_normal_state");
        }
        let Some(snapshot) = self.inner.windows.snapshot_by_identity(ctx.identity) else {
            return skip("identity_unverifiable");
        };
        let info = self.inner.windows.snapshot_info(&snapshot);
        if info.pre_visible.is_none() || info.show_cmd != SHOW_CMD_NORMAL {
            return skip("non_normal_state");
        }
        let identity = self.inner.windows.identity_of(&snapshot);
        if let Some(check) = &ctx.placement {
            if self.inner.windows.tick_ms() >= check.deadline_ms {
                return skip("placement_deadline");
            }
        }
        // 适配尺寸按所属屏 DPI 换算逻辑像素留痕（无 DPI 整字段省略，见契约）。
        let fitted_dpi = self
            .inner
            .windows
            .monitor_of_snapshot(&snapshot)
            .and_then(|monitor| monitor.dpi);
        if !self.eligible_since_resume(ctx.appeared_at_ms) {
            return skip("stale_observation_source");
        }
        let Some((token, window_id)) =
            self.auto_fit_begin_pending(&identity, &snapshot, ctx.serial)
        else {
            return skip("undo_busy");
        };
        // 先登记撤销再标记自写。若标记期间发生暂停，撤销待决组按未写入结束。
        let before_mark = self.inner.windows.tick_ms();
        let Some(finish_mark) = mark_if_idle(&identity) else {
            let _ = self.lock_undo().finish_fit(&token, &identity, false);
            return skip("interaction_unknown");
        };
        // 登记撤销与询问观察器均可能耗时。留到标记后再核实桌面，避免使用过时的遮挡关系。
        if let Some(check) = &ctx.placement {
            if self.inner.windows.tick_ms() >= check.deadline_ms || !(check.verify)(&snapshot) {
                finish_mark(false);
                let _ = self.lock_undo().finish_fit(&token, &identity, false);
                return skip("placement_context_changed");
            }
        }
        // 标记也可能等待外部响应。最后一次准入后视作在途，退出须等其撤销收尾。
        if !self.eligible_since_resume(ctx.appeared_at_ms) {
            finish_mark(false);
            let _ = self.lock_undo().finish_fit(&token, &identity, false);
            return skip("stale_observation_source");
        }
        if ctx
            .placement
            .as_ref()
            .is_some_and(|check| self.inner.windows.tick_ms() >= check.deadline_ms)
        {
            finish_mark(false);
            let _ = self.lock_undo().finish_fit(&token, &identity, false);
            return skip("placement_deadline");
        }
        let write_started_ms = self.inner.windows.tick_ms();
        finish_mark(true);
        let mut outcome = self
            .inner
            .windows
            .write_snapshot_no_restore(&snapshot, target);
        if let Some(check) = &ctx.placement {
            let readback_ms = self.inner.windows.tick_ms();
            self.inner.logger.log(&format!(
                "auto_fit placement window={} select_to_write_ms={} select_to_readback_ms={} write_to_readback_ms={}",
                ctx.serial,
                write_started_ms.saturating_sub(check.started_ms),
                readback_ms.saturating_sub(check.started_ms),
                readback_ms.saturating_sub(write_started_ms)
            ));
            let timeout = readback_ms >= check.deadline_ms;
            let invalid_readback = outcome
                .actual
                .is_some_and(|actual| !(check.readback_clear)(actual));
            if outcome.counts_as_affected && (timeout || invalid_readback) {
                let restored = self.auto_fit_local_only().is_some_and(|local_only| {
                    self.inner
                        .windows
                        .probe_auto_fit(&identity, &local_only)
                        .is_ok_and(|probe| {
                            probe.display_state == DisplayState::Normal
                                && outcome
                                    .actual
                                    .is_some_and(|actual| probe.rect == Some(actual))
                        })
                        && self
                            .inner
                            .windows
                            .restore_snapshot_no_restore(&snapshot)
                            .succeeded
                });
                outcome.counts_as_affected = !restored;
                outcome.outcome_kind = if restored { "restored" } else { "partial" }.into();
                outcome.reason_code = match (timeout, restored) {
                    (true, true) => "placement_timeout_restored",
                    (true, false) => "placement_timeout_restore_unverified",
                    (false, true) => "placement_overlap_restored",
                    (false, false) => "placement_overlap_restore_unverified",
                }
                .into();
                if restored {
                    outcome.actual = info.pre_visible;
                }
            }
        }
        self.finish_write_protection(&identity, before_mark, true);
        let affected = outcome.counts_as_affected;
        let (state, bound_group, undo_finish_ok) = {
            let mut undo = self.lock_undo();
            let finish = undo.finish_fit_with_mode(&token, &identity, affected, true);
            if let Err(error) = &finish {
                self.inner.logger.log(&format!(
                    "auto_fit undo finish failed window={window_id} error={error:?}"
                ));
            }
            let gid = if affected {
                undo.latest_group_id()
            } else {
                None
            };
            // 收尾成功也包括零影响时取消待决组，不能据此判断恢复结果。
            (undo.undo_state(), gid, finish.is_ok())
        };
        let mut toast_issued = false;
        // 未变化/未受影响不发射撤销事件、不刷新托盘（S-1）。
        if affected {
            self.emit_undo_state(&state);
            // 写窗成功且回读确认（与审计 adapted 同口径）才签发绑定提示（#170）；
            // fittedSize 取回读物理尺寸按所属屏 DPI 换算，无 DPI 省略不猜。
            if outcome.outcome_kind == "succeeded" {
                if let Some(gid) = bound_group {
                    let physical = outcome.actual.unwrap_or(target);
                    let fitted = crate::ipc::auto_fit::logical_fitted_size(
                        physical.width,
                        physical.height,
                        fitted_dpi,
                    );
                    self.issue_auto_fit_toast(gid, 1, fitted);
                    // 只确认签发调用已返回，提示是否可见仍需另验。
                    toast_issued = true;
                }
            } else {
                // 已入栈新组但未达成功口径（如 partial）：不签发新提示，
                // 旧 shown 绑定组已不再最新，及时推 superseded（锁外调用，
                // 其内部按 undo→toast 的先后分离口径取最新组再定格）。
                self.toast_supersede_if_stale();
            }
        }
        let elapsed_ms = self
            .inner
            .windows
            .tick_ms()
            .saturating_sub(ctx.appeared_at_ms);
        let adapted = outcome.outcome_kind == "succeeded";
        self.inner.logger.log(&format!(
            "auto_fit window={} window_id={window_id} elapsed_ms={elapsed_ms} pre_visible={} show_cmd={} target={} actual={} outcome={} reason={} affected={affected} undo_finish_ok={undo_finish_ok} toast_issued={toast_issued}",
            ctx.serial,
            format_rect(info.pre_visible),
            info.show_cmd,
            format_rect(Some(target)),
            format_rect(outcome.actual),
            sanitize_code(&outcome.outcome_kind),
            sanitize_code(&outcome.reason_code)
        ));
        self.emit_auto_fit_audit(AutoFitAuditRecord {
            serial: ctx.serial,
            elapsed_ms,
            outcome_kind: outcome.outcome_kind.clone(),
            reason_code: outcome.reason_code.clone(),
            changed: adapted,
            adapted,
        });
    }
}

/// 探针失败按门禁维度映射（#168 L2）：全部探针码准确落到对应维度，
/// 策略固定优先级据此精确区分；未识别或非预期码（含生命周期类与未知
/// 回退码）一律按身份不明 Fail-Closed。隐私读取失败仍强制隐私不明，
/// 但不掩盖更高优先级的身份/有效性错误（`gate_skip_reason` 顺序决定）。
fn apply_probe_failure(
    original: GateSnapshot,
    reason_code: &str,
    privacy_failed: bool,
) -> GateSnapshot {
    let mut gate = original;
    match reason_code {
        "identity_changed" => gate.identity = IdentityState::Changed,
        "invalid_window" => gate.validity = WindowValidity::Invalid,
        "privacy_app" => gate.privacy = PrivacyState::Private,
        "privacy_unverifiable" => gate.privacy = PrivacyState::Unknown,
        "elevation_blocked" => gate.elevation = ElevationState::Elevated,
        "elevation_unverifiable" => gate.elevation = ElevationState::Unknown,
        "permission_denied" => gate.permission = AdjustPermission::Denied,
        "permission_unknown" => gate.permission = AdjustPermission::Unknown,
        "user_interacting_drag" => gate.interaction = InteractionState::Dragging,
        "user_interacting_typing" => gate.interaction = InteractionState::Typing,
        "interaction_unknown" => gate.interaction = InteractionState::Unknown,
        "identity_unverifiable"
        | "unverified_process_path"
        | "existing_at_startup"
        | "reshown_existing_window"
        | "duplicate_event"
        | "unknown_origin" => {
            gate.identity = IdentityState::Unknown;
        }
        _ => gate.identity = IdentityState::Unknown,
    }
    if privacy_failed {
        gate.privacy = PrivacyState::Unknown;
    }
    gate
}

/// 可选布尔的脱敏日志文本（缺失记 `none`，绝不伪造）。
fn format_opt_bool(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "none",
    }
}

/// 可选毫秒值的脱敏日志文本（缺失记 `none`，绝不伪造）。
fn format_opt_u32(value: Option<u32>) -> String {
    match value {
        Some(number) => number.to_string(),
        None => "none".to_owned(),
    }
}

/// 写批准段上下文（候选已在上层消费，此处只携带只读引用）。
struct WriteApprovedCtx<'a, B: WindowBackend> {
    serial: u64,
    appeared_at_ms: u64,
    identity: &'a B::Identity,
    record_now: &'a Option<ManualGeometry>,
    converted: Result<Rect, &'static str>,
    probe_display: Option<DisplayState>,
    discovered_fingerprint: &'a Option<super::ManualFingerprint>,
    placement: Option<PlacementCheck<'a, B>>,
}

pub(in crate::runtime) struct PlacementCheck<'a, B: WindowBackend> {
    pub started_ms: u64,
    pub deadline_ms: u64,
    pub verify: &'a dyn Fn(&B::Snapshot) -> bool,
    pub readback_clear: &'a dyn Fn(Rect) -> bool,
}
