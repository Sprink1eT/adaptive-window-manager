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
use super::first_placement::{FirstPlacementPending, PendingMode};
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
    pub(super) fn auto_fit_probe_gate(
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
        wait: impl Fn() -> WaitInteractionState,
        mark_if_idle: impl Fn(&B::Identity) -> Option<F>,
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
        let (record_now, converted, fp_live_ok) = match &pending.mode {
            PendingMode::Cached => {
                let record_now = pending
                    .app_key_text
                    .as_deref()
                    .and_then(|key| self.inner.store.get_manual_geometry(key));
                let converted = convert_record(
                    record_now.as_ref(),
                    &self.inner.windows.enumerate_monitors(),
                );
                (record_now, converted, true)
            }
            PendingMode::FirstPlacement(fp) => {
                let live_ok = self.verify_live_desktop_for_first_placement(fp, &pending.identity);
                (None, Ok(fp.target_rect), live_ok)
            }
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
            let obs = PreWriteObservation {
                gate: fresh_gate,
                wait_interaction,
                switch_enabled: effective,
                switch_generation: generation,
                now_ms: self.inner.windows.tick_ms(),
            };
            match &pending.mode {
                PendingMode::Cached => policy.verify_before_write(pending.candidate, obs),
                PendingMode::FirstPlacement(fp) => {
                    let current_rev = (fp_live_ok
                        && self.first_placement_still_valid(
                            fp.first_placement_generation,
                            fp.desktop_revision,
                        ))
                    .then_some(fp.desktop_revision);
                    policy.verify_first_placement_before_write(pending.candidate, obs, current_rev)
                }
            }
        };
        let fp_pending = match &pending.mode {
            PendingMode::Cached => None,
            PendingMode::FirstPlacement(fp) => Some(fp),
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
                        source_generation: pending.source_generation,
                        original_gate: pending.gate,
                        appeared_at_ms,
                        identity: &pending.identity,
                        record_now: &record_now,
                        converted,
                        probe_display,
                        discovered_fingerprint: &pending.record_fingerprint,
                        first_placement: fp_pending,
                    },
                    &wait,
                    &mark_if_idle,
                );
            }
        }
        if fp_pending.is_some() {
            drop(_guard);
            self.refresh_first_placement_cache();
        }
    }

    /// 复核全过后的写入段：指纹/普通态/快照核验 → 撤销登记 → 标记 → 写 → 收尾。
    fn auto_fit_write_approved<F: FnOnce(bool)>(
        &self,
        ctx: WriteApprovedCtx<'_, B>,
        wait: &impl Fn() -> WaitInteractionState,
        mark_if_idle: &impl Fn(&B::Identity) -> Option<F>,
    ) {
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={} reason={reason}",
                ctx.serial
            ));
            self.audit_skip(ctx.serial, ctx.appeared_at_ms, reason);
        };
        // 存储记录在发现后被改写则放弃（与策略修订双重防线）。
        if ctx.first_placement.is_none()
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
        if ctx.first_placement.is_some()
            && !self.inner.windows.snapshot_has_trusted_dwm_frame(&snapshot)
        {
            return skip("untrusted_frame_bounds");
        }
        let identity = self.inner.windows.identity_of(&snapshot);
        let monitor = self.inner.windows.monitor_of_snapshot(&snapshot);
        if let Some(fp) = ctx.first_placement {
            let monitor_ok = monitor
                .as_ref()
                .is_some_and(|m| m.monitor_key == fp.monitor_key && m.work_area == fp.work_area);
            if info.pre_visible != Some(fp.incoming_frame)
                || !monitor_ok
                || !wm_core::layout::first_placement::is_strict_bidirectional_improvement(
                    fp.work_area,
                    fp.existing_frame,
                    fp.incoming_frame,
                    target,
                )
            {
                return skip("desktop_changed");
            }
        }
        // 适配尺寸按所属屏 DPI 换算逻辑像素留痕（无 DPI 整字段省略，见契约）。
        let fitted_dpi = monitor.and_then(|m| m.dpi);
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
        // 标记也可能等待外部响应。最后一次准入后视作在途，退出须等其撤销收尾。
        if !self.eligible_since_resume(ctx.appeared_at_ms) {
            finish_mark(false);
            let _ = self.lock_undo().finish_fit(&token, &identity, false);
            return skip("stale_observation_source");
        }
        if let Some(fp) = ctx.first_placement {
            if self.inner.windows.tick_ms() > fp.deadline_ms {
                finish_mark(false);
                let _ = self.lock_undo().finish_fit(&token, &identity, false);
                return skip("candidate_expired");
            }
        }
        finish_mark(true);
        let outcome = self
            .inner
            .windows
            .write_snapshot_no_restore(&snapshot, target);
        self.finish_write_protection(&identity, before_mark, true);
        let mut outcome_kind = outcome.outcome_kind.clone();
        let mut reason_code = outcome.reason_code.clone();
        let mut affected = outcome.counts_as_affected;
        // 001-A 写后回读复核（ADR 0020）：仅在 succeeded 且实时桌面与两窗仍满足 0020 时放行；
        // 否则沿用原观察实例重验安全后才恢复，用户已接管时绝不再写并保留真实结果与撤销责任。
        if let Some(fp) = ctx.first_placement {
            if affected {
                let readback_ok = outcome_kind == "succeeded"
                    && outcome.actual.is_some_and(|actual| {
                        self.verify_post_write_first_placement(fp, &identity, actual)
                    });
                if !readback_ok {
                    let (next_affected, next_kind, next_reason) = self
                        .recover_first_placement_if_safe(
                            &identity,
                            &snapshot,
                            ctx.source_generation,
                            ctx.appeared_at_ms,
                            ctx.original_gate,
                            ctx.serial,
                            &outcome_kind,
                            &reason_code,
                            wait,
                            mark_if_idle,
                        );
                    affected = next_affected;
                    outcome_kind = next_kind;
                    reason_code = next_reason;
                }
            }
        }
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
            if outcome_kind == "succeeded" {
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
                // 已入栈新组但未达成功口径（如 partial/recovery_failed）：不签发新提示，
                // 旧 shown 绑定组已不再最新，及时推 superseded（锁外调用，
                // 其内部按 undo→toast 的先后分离口径取最新组再定格）。
                self.toast_supersede_if_stale();
            }
        }
        let now_ms = self.inner.windows.tick_ms();
        let elapsed_ms = now_ms.saturating_sub(ctx.appeared_at_ms);
        let adapted = outcome_kind == "succeeded";
        let fp_timing = ctx
            .first_placement
            .map(|fp| {
                format!(
                    " select_to_readback_ms={}",
                    now_ms.saturating_sub(fp.selected_at_ms)
                )
            })
            .unwrap_or_default();
        self.inner.logger.log(&format!(
            "auto_fit window={} window_id={window_id} elapsed_ms={elapsed_ms} pre_visible={} show_cmd={} target={} actual={} outcome={} reason={} affected={affected} undo_finish_ok={undo_finish_ok} toast_issued={toast_issued}{fp_timing}",
            ctx.serial,
            format_rect(info.pre_visible),
            info.show_cmd,
            format_rect(Some(target)),
            format_rect(outcome.actual),
            sanitize_code(&outcome_kind),
            sanitize_code(&reason_code)
        ));
        self.emit_auto_fit_audit(AutoFitAuditRecord {
            serial: ctx.serial,
            elapsed_ms,
            outcome_kind,
            reason_code,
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
    source_generation: u64,
    original_gate: GateSnapshot,
    appeared_at_ms: u64,
    identity: &'a B::Identity,
    record_now: &'a Option<ManualGeometry>,
    converted: Result<Rect, &'static str>,
    probe_display: Option<DisplayState>,
    discovered_fingerprint: &'a Option<super::ManualFingerprint>,
    first_placement: Option<&'a FirstPlacementPending<B::Identity>>,
}
