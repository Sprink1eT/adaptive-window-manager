//! 写前探针失败映射回归（#168 L2）：全部探针错误码须按门禁维度精确区分，
//! 而非折叠为身份不明；隐私读取失败与等待期交互的优先级保持不变，
//! 每条失败路径均断言零写入、零标记与撤销安全。
use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, ElevationState, GateSnapshot, IdentityState, InteractionState,
    NewWindowOrigin, PrivacyState, WaitInteractionState, WindowId, WindowValidity,
};
use wm_store::ManualGeometry;

use super::super::auto_fit::AutoFitAuditRecord;
use super::super::demo_actions::{AutoFitInteractionDiag, AutoFitProbeError};
use super::super::{LaunchMode, StorePort};
use super::window_fake::{FakeIdentity, FakeSnapshot};
use super::{build_runtime, rect, FakeRuntime};

const APP_KEY: &str = "app_0123456789abcdef0123456789abcdef";
const APP_RAW: u64 = 0x0123_4567_89ab_cdef;
const SERIAL: u64 = 400;

fn gate() -> GateSnapshot {
    GateSnapshot {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        window_id: WindowId::new(SERIAL).expect("测试 WindowId"),
        window_generation: 1,
        identity: IdentityState::Verified,
        validity: WindowValidity::Valid,
        privacy: PrivacyState::NotPrivate,
        elevation: ElevationState::NotElevated,
        permission: AdjustPermission::Allowed,
        interaction: InteractionState::Idle,
    }
}

struct ProbeOutcome {
    reason_code: String,
    log: String,
    write_empty: bool,
    mark_empty: bool,
    can_undo: bool,
    history_depth: u32,
}

/// 单次探针失败全链：种子缓存 → 启用 → 发现 → 注入探针错误 → 写前判定。
fn run_case(code: &str, wait: WaitInteractionState, privacy_failed: bool) -> ProbeOutcome {
    run_case_with(code, wait, privacy_failed, None)
}

fn run_case_with(
    code: &str,
    wait: WaitInteractionState,
    privacy_failed: bool,
    interaction: Option<AutoFitInteractionDiag>,
) -> ProbeOutcome {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    rig.store
        .put_manual_geometry(&ManualGeometry {
            app_key: APP_KEY.to_owned(),
            offset_x: 10,
            offset_y: 20,
            width: 800,
            height: 600,
            dpi: 96,
            monitor_key: "mon_main".to_owned(),
        })
        .expect("种子记录应落库");
    {
        let mut state = rig.windows.state.lock().unwrap();
        state
            .by_identity
            .insert(7, FakeSnapshot::new(7, "app.exe", rect(50, 50, 400, 300)));
        state.probe_result = Err(AutoFitProbeError {
            reason_code: code.to_owned(),
            interaction,
        });
        state.tick = 1000;
    }
    let records = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    set_tap(&runtime, records.clone());
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = runtime
        .auto_fit_discover(
            gate(),
            NewWindowOrigin::NewlyAppeared,
            950,
            960,
            FakeIdentity(7),
            Some(APP_KEY.to_owned()),
        )
        .expect("应命中候选");
    if privacy_failed {
        rig.store
            .fail_local_only
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    runtime.auto_fit_prewrite(pending, wait);
    let undo = runtime.undo_state_ipc().expect("撤销状态应可读");
    let state = rig.windows.state.lock().unwrap();
    let reason_code = records
        .lock()
        .unwrap()
        .last()
        .map(|record: &AutoFitAuditRecord| record.reason_code.clone())
        .unwrap_or_default();
    ProbeOutcome {
        reason_code,
        log: rig.logger.joined(),
        write_empty: state.write_no_restore_calls.is_empty(),
        mark_empty: state.mark_calls.is_empty(),
        can_undo: undo.can_undo,
        history_depth: undo.history_depth,
    }
}

fn set_tap(runtime: &FakeRuntime, sink: std::sync::Arc<std::sync::Mutex<Vec<AutoFitAuditRecord>>>) {
    let tap: std::sync::Arc<dyn Fn(&AutoFitAuditRecord) + Send + Sync> =
        std::sync::Arc::new(move |record| sink.lock().unwrap().push(record.clone()));
    *runtime.inner.auto_fit.outcome_tap.lock().unwrap() = Some(tap);
}

fn assert_skip_safe(outcome: &ProbeOutcome, code: &str) {
    assert!(outcome.write_empty, "{code}: 探针失败须零写入");
    assert!(outcome.mark_empty, "{code}: 探针失败须零自写标记");
    assert!(!outcome.can_undo, "{code}: 不得留下可撤销组");
    assert_eq!(outcome.history_depth, 0, "{code}: 撤销深度须为零");
    assert!(
        outcome.log.contains(&format!(
            "auto_fit probe skipped window={SERIAL} reason={code}"
        )),
        "{code}: 匿名日志须记原始探针原因码，实际日志: {}",
        outcome.log
    );
}

#[test]
fn 探针失败全变体按门禁维度映射且零写入零标记() {
    let cases: [(&str, &str); 19] = [
        ("identity_changed", "window_identity_changed"),
        ("identity_unverifiable", "window_identity_unknown"),
        ("unverified_process_path", "window_identity_unknown"),
        ("invalid_window", "window_invalid"),
        ("privacy_app", "privacy_blocked"),
        ("privacy_unverifiable", "privacy_unknown"),
        ("elevation_blocked", "elevation_blocked"),
        ("elevation_unverifiable", "elevation_unknown"),
        ("permission_denied", "permission_denied"),
        ("permission_unknown", "permission_unknown"),
        ("user_interacting_drag", "user_interacting"),
        ("user_interacting_typing", "user_interacting"),
        ("interaction_unknown", "interaction_unknown"),
        ("existing_at_startup", "window_identity_unknown"),
        ("reshown_existing_window", "window_identity_unknown"),
        ("duplicate_event", "window_identity_unknown"),
        ("unknown_origin", "window_identity_unknown"),
        ("unsupported_platform", "window_identity_unknown"),
        ("unexpected_code", "window_identity_unknown"),
    ];
    for (code, expected) in cases {
        let outcome = run_case(code, WaitInteractionState::NoInteraction, false);
        assert_eq!(outcome.reason_code, expected, "{code} 审计原因码");
        assert!(
            outcome.log.contains(&format!(
                "auto_fit skipped window={SERIAL} reason={expected}"
            )),
            "{code}: 策略跳过日志须记映射后原因码，实际日志: {}",
            outcome.log
        );
        assert_skip_safe(&outcome, code);
        assert!(
            !outcome
                .log
                .contains(&format!("auto_fit probe interaction window={SERIAL}")),
            "{code}: 无交互诊断时不得写交互诊断行，实际日志: {}",
            outcome.log
        );
    }
}

#[test]
fn 隐私读取失败优先于低优先级探针错误() {
    for code in [
        "elevation_blocked",
        "permission_denied",
        "interaction_unknown",
    ] {
        let outcome = run_case(code, WaitInteractionState::NoInteraction, true);
        assert_eq!(outcome.reason_code, "privacy_unknown", "{code}");
        assert_skip_safe(&outcome, code);
    }
}

#[test]
fn 隐私读取失败不掩盖高优先级探针错误() {
    let outcome = run_case(
        "identity_changed",
        WaitInteractionState::NoInteraction,
        true,
    );
    assert_eq!(outcome.reason_code, "window_identity_changed");
    assert_skip_safe(&outcome, "identity_changed");
    let outcome = run_case("invalid_window", WaitInteractionState::NoInteraction, true);
    assert_eq!(outcome.reason_code, "window_invalid");
    assert_skip_safe(&outcome, "invalid_window");
}

#[test]
fn 等待期交互优先于写前门禁错误() {
    for code in ["interaction_unknown", "permission_denied"] {
        let outcome = run_case(code, WaitInteractionState::Observed, false);
        assert_eq!(outcome.reason_code, "user_interacting", "{code}");
        assert_skip_safe(&outcome, code);
    }
}

#[test]
fn 探针交互失败同次写出脱敏诊断行() {
    let outcome = run_case_with(
        "interaction_unknown",
        WaitInteractionState::NoInteraction,
        false,
        Some(AutoFitInteractionDiag {
            detail_code: "gui_query_failed",
            signals_complete: false,
            gui_present: false,
            in_move_size: None,
            focused: None,
            caret_visible: None,
            last_input_age_ms: Some(42),
            typing_idle_ms: 1_000,
        }),
    );
    assert_eq!(outcome.reason_code, "interaction_unknown");
    assert!(
        outcome.log.contains(&format!(
            "auto_fit probe interaction window={SERIAL} detail=gui_query_failed \
             complete=false gui_present=false in_move_size=none focused=none \
             caret_visible=none last_input_age_ms=42 typing_idle_ms=1000"
        )),
        "同次交互诊断行须含全部脱敏字段，实际日志: {}",
        outcome.log
    );
    assert_skip_safe(&outcome, "interaction_unknown");
}
