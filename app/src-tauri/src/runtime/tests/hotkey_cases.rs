//! 启动模式、热键整表设置与设置回读场景（T-01~T-09、T-17 的 83c 部分）。

use super::super::hotkeys::HotkeyControl;
use super::super::parse_launch_mode;
use super::*;

use crate::ipc::error::IpcError;
use crate::ipc::types::{
    HotkeyAction as IpcAction, HotkeyApplyOutcome, HotkeyBinding, HotkeyErrorCode,
    MotionLevel as IpcMotion, SetHotkeyBindingsRequest, Settings as IpcSettings,
    WindowBackground as IpcBackground,
};

pub(crate) fn b(action: IpcAction, chord: Option<&str>) -> HotkeyBinding {
    HotkeyBinding {
        action,
        chord: chord.map(str::to_owned),
    }
}

pub(crate) fn req(bindings: Vec<HotkeyBinding>) -> SetHotkeyBindingsRequest {
    SetHotkeyBindingsRequest { bindings }
}

pub(crate) fn saved(runtime: &FakeRuntime) -> Vec<HotkeyBinding> {
    runtime.list_hotkey_bindings_ipc().unwrap().bindings
}

pub(crate) fn chord_of(bindings: &[HotkeyBinding], action: IpcAction) -> Option<String> {
    bindings
        .iter()
        .find(|binding| binding.action == action)
        .and_then(|binding| binding.chord.clone())
}

fn invalid_arg(error: &IpcError) -> (&str, &str) {
    match error {
        IpcError::InvalidArgument { field, reason, .. } => (field, reason),
        other => panic!("期望 invalid_argument，实际 {other:?}"),
    }
}

pub(crate) fn active_names(rig: &TestRig) -> Vec<String> {
    rig.hotkeys
        .active_registered()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

#[test]
fn parse_launch_mode_exact_and_autostart_rules() {
    let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(parse_launch_mode(&args(&[])), LaunchMode::Normal);
    assert_eq!(
        parse_launch_mode(&args(&["AdaptiveWM.exe"])),
        LaunchMode::Normal
    );
    assert_eq!(
        parse_launch_mode(&args(&["AdaptiveWM.exe", "--m1-acceptance-demo"])),
        LaunchMode::AcceptanceDemo
    );
    // 自启绝不能带入验收参数：同时出现时强制普通模式。
    assert_eq!(
        parse_launch_mode(&args(&["--autostart", "--m1-acceptance-demo"])),
        LaunchMode::Normal
    );
    assert_eq!(
        parse_launch_mode(&args(&["--autostart"])),
        LaunchMode::Normal
    );
    // 必须精确匹配，带值形式不算。
    assert_eq!(
        parse_launch_mode(&args(&["--m1-acceptance-demo=true"])),
        LaunchMode::Normal
    );
}

#[test]
fn normal_mode_zero_registration_and_missing_actions_unbind() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    assert_eq!(rig.hotkeys.register_calls(), 0, "普通模式不得注册任何热键");
    assert!(active_names(&rig).is_empty());
    let before = saved(&runtime);
    assert_eq!(before.len(), 10);
    assert_eq!(
        chord_of(&before, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F")
    );
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![b(IpcAction::Fit, Some("Ctrl+Alt+G"))]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::Applied);
    assert_eq!(rig.hotkeys.register_calls(), 0, "普通模式保存不得抢系统键");
    let after = saved(&runtime);
    assert_eq!(
        chord_of(&after, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+G")
    );
    assert_eq!(chord_of(&after, IpcAction::Undo), None, "缺失动作等于解绑");
    assert_eq!(chord_of(&after, IpcAction::Arrange), None);
}

#[test]
fn acceptance_mode_registers_only_fit_and_undo() {
    let (runtime, rig) = demo_runtime();
    assert_eq!(rig.hotkeys.register_calls(), 2);
    assert_eq!(active_names(&rig), ["fit", "undo"]);
    let bindings = saved(&runtime);
    assert_eq!(bindings.len(), 10);
    assert!(bindings.iter().all(|binding| binding.chord.is_some()));
}

#[test]
fn startup_1409_skips_without_rewriting_saved_table() {
    let (runtime, rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    rig.hotkeys.fail_vk(vk_of("F"));
    runtime.start().unwrap();
    assert_eq!(
        active_names(&rig),
        ["undo"],
        "被占的 fit 跳过，undo 正常注册"
    );
    assert_eq!(
        rig.hotkeys.register_calls(),
        2,
        "fit 试探一次 + undo 注册一次"
    );
    let bindings = saved(&runtime);
    assert_eq!(
        chord_of(&bindings, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F"),
        "启动跳过绝不能回写为解绑"
    );
    assert!(rig.logger.contains("hotkey startup skipped action=fit"));
    assert!(rig.logger.contains("already_registered"));
}

#[test]
fn set_hotkey_missing_actions_unbind_in_demo_mode() {
    let (runtime, rig) = demo_runtime();
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+H")),
        ]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::Applied);
    let bindings = saved(&runtime);
    assert_eq!(
        chord_of(&bindings, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+G")
    );
    assert_eq!(
        chord_of(&bindings, IpcAction::Undo).as_deref(),
        Some("Ctrl+Alt+H")
    );
    for action in [
        IpcAction::Reprobe,
        IpcAction::Save,
        IpcAction::CycleStack,
        IpcAction::CycleStackBack,
        IpcAction::Arrange,
        IpcAction::VideoFit,
        IpcAction::ToggleCapsule,
        IpcAction::OpenSettings,
    ] {
        assert_eq!(chord_of(&bindings, action), None, "{action:?} 应解绑");
    }
    let active = rig.hotkeys.active_registered().unwrap();
    assert_eq!(
        active.get("fit").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+G".to_owned())
    );
    assert_eq!(
        active.get("undo").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+H".to_owned())
    );
}

#[test]
fn set_hotkey_duplicate_action_rejected_without_side_effects() {
    let (runtime, rig) = demo_runtime();
    let calls = rig.hotkeys.register_calls();
    let error = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+F")),
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
        ]))
        .unwrap_err();
    assert_eq!(invalid_arg(&error), ("bindings", "duplicate_action"));
    assert_eq!(rig.hotkeys.register_calls(), calls, "拒绝不得碰系统");
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F"),
        "拒绝不得写库"
    );
}

#[test]
fn set_hotkey_nonpersistent_and_bare_rejected() {
    let (runtime, rig) = demo_runtime();
    let calls = rig.hotkeys.register_calls();
    let shift_only = runtime
        .set_hotkey_bindings_ipc(&req(vec![b(IpcAction::Fit, Some("Shift+F"))]))
        .unwrap_err();
    match shift_only {
        IpcError::HotkeyInvalidChord {
            action,
            reason_code,
            ..
        } => {
            assert_eq!(action, IpcAction::Fit);
            assert_eq!(reason_code, HotkeyErrorCode::NotPersistent);
        }
        other => panic!("期望 hotkey_invalid_chord，实际 {other:?}"),
    }
    let bare = runtime
        .set_hotkey_bindings_ipc(&req(vec![b(IpcAction::Fit, Some("F"))]))
        .unwrap_err();
    match bare {
        IpcError::HotkeyInvalidChord { reason_code, .. } => {
            assert_eq!(reason_code, HotkeyErrorCode::MissingModifier);
        }
        other => panic!("期望 hotkey_invalid_chord，实际 {other:?}"),
    }
    assert_eq!(rig.hotkeys.register_calls(), calls);
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F")
    );
}

#[test]
fn set_hotkey_normalized_duplicate_and_reserved_rejected() {
    let (runtime, rig) = demo_runtime();
    let calls = rig.hotkeys.register_calls();
    let dup = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+F")),
            b(IpcAction::Undo, Some("alt+ctrl+f")),
        ]))
        .unwrap_err();
    match dup {
        IpcError::HotkeyTargetDuplicates { groups, .. } => {
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].chord, "Ctrl+Alt+F");
            assert_eq!(groups[0].actions, [IpcAction::Fit, IpcAction::Undo]);
        }
        other => panic!("期望 hotkey_target_duplicates，实际 {other:?}"),
    }
    let reserved = runtime
        .set_hotkey_bindings_ipc(&req(vec![b(IpcAction::Fit, Some("Win+L"))]))
        .unwrap_err();
    match reserved {
        IpcError::HotkeyTargetReserved { hits, .. } => {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].action, IpcAction::Fit);
            assert_eq!(hits[0].chord, "Win+L");
        }
        other => panic!("期望 hotkey_target_reserved，实际 {other:?}"),
    }
    assert_eq!(rig.hotkeys.register_calls(), calls);
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F")
    );
}

#[test]
fn settings_roundtrip_and_initial_undo_idle() {
    let (runtime, _rig) = demo_runtime();
    let initial = runtime.get_settings_ipc().unwrap();
    assert_eq!(initial.settings.window_background, IpcBackground::Mica);
    assert_eq!(initial.settings.motion_level, IpcMotion::Full);
    let written = runtime
        .set_settings_ipc(&crate::ipc::types::SetSettingsRequest {
            settings: IpcSettings {
                window_background: IpcBackground::Solid,
                motion_level: IpcMotion::Off,
                auto_fit_onboarding: crate::ipc::types::AutoFitOnboarding::Unseen,
            },
        })
        .unwrap();
    assert_eq!(written.settings.window_background, IpcBackground::Solid);
    assert_eq!(written.settings.motion_level, IpcMotion::Off);
    assert_eq!(
        runtime.get_settings_ipc().unwrap().settings,
        written.settings
    );
    let state = runtime.undo_state_ipc().unwrap();
    assert!(state.validate().is_ok());
    assert!(!state.can_undo && state.history_depth == 0 && state.last_failure.is_none());
}

#[test]
fn first_choice_enables_real_switch_and_tray_change_persists() {
    use crate::ipc::types::{AutoFitOnboarding, SetSettingsRequest};
    let (runtime, _) = super::build_runtime(super::LaunchMode::Normal, true);
    runtime.set_auto_fit_authorized(false);
    assert!(runtime.begin_user_session(false));
    assert!(!runtime.is_auto_fit_dev_enabled());
    let mut settings = runtime.get_settings_ipc().unwrap().settings;
    settings.auto_fit_onboarding = AutoFitOnboarding::Enabled;
    runtime
        .set_settings_ipc(&SetSettingsRequest { settings })
        .unwrap();
    assert_eq!(runtime.auto_fit_tray_checked(), Some(true));
    assert!(runtime.auto_fit_snapshot_ipc().switch_enabled);
    assert!(runtime.commit_auto_fit_toggle(false));
    // 重试迟到的初始化请求不能推翻托盘里刚做出的选择。
    assert!(runtime
        .set_settings_ipc(&SetSettingsRequest { settings })
        .is_err());
    assert_eq!(runtime.auto_fit_tray_checked(), Some(false));
    assert_eq!(
        runtime
            .get_settings_ipc()
            .unwrap()
            .settings
            .auto_fit_onboarding,
        AutoFitOnboarding::KeptOff
    );
}

#[test]
fn onboarding_restores_only_explicit_choices_in_regular_sessions() {
    use wm_store::AutoFitOnboarding::{Enabled, KeptOff, Unseen};
    for (mode, autostart, dev, choice, ask, checked) in [
        (LaunchMode::Normal, false, false, Unseen, true, None),
        (LaunchMode::Normal, false, false, Enabled, false, Some(true)),
        (
            LaunchMode::Normal,
            false,
            false,
            KeptOff,
            false,
            Some(false),
        ),
        (LaunchMode::Normal, true, false, Enabled, false, None),
        (LaunchMode::Normal, false, true, Enabled, false, Some(false)),
        (
            LaunchMode::AcceptanceDemo,
            false,
            false,
            Enabled,
            false,
            None,
        ),
    ] {
        let (runtime, rig) = build_runtime(mode, true);
        runtime.set_auto_fit_authorized(dev);
        rig.store
            .set_settings(AppSettings {
                auto_fit_onboarding: choice,
                ..AppSettings::default()
            })
            .unwrap();
        assert_eq!(runtime.begin_user_session(autostart), ask);
        assert_eq!(runtime.auto_fit_tray_checked(), checked);
        assert!(!runtime.begin_user_session(autostart), "不得重复打开介绍");
        assert_eq!(
            rig.store.get_settings().unwrap().auto_fit_onboarding,
            choice
        );
    }
}

#[test]
fn onboarding_failed_save_revokes_observation_and_keeps_choice_open() {
    use crate::ipc::types::{AutoFitOnboarding, SetSettingsRequest};
    use std::sync::atomic::Ordering;
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    runtime.set_auto_fit_authorized(false);
    assert!(runtime.begin_user_session(false));
    let mut settings = runtime.get_settings_ipc().unwrap().settings;
    settings.auto_fit_onboarding = AutoFitOnboarding::Enabled;
    rig.store.fail_settings.store(true, Ordering::SeqCst);
    assert!(runtime
        .set_settings_ipc(&SetSettingsRequest { settings })
        .is_err());
    assert_eq!(runtime.auto_fit_tray_checked(), None);
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert_eq!(
        runtime
            .get_settings_ipc()
            .unwrap()
            .settings
            .auto_fit_onboarding,
        AutoFitOnboarding::Unseen
    );
    rig.store.fail_settings.store(false, Ordering::SeqCst);
    settings.auto_fit_onboarding = AutoFitOnboarding::KeptOff;
    runtime
        .set_settings_ipc(&SetSettingsRequest { settings })
        .unwrap();
    assert_eq!(runtime.auto_fit_tray_checked(), Some(false));
    assert!(runtime.commit_auto_fit_toggle(false));
    assert_eq!(runtime.auto_fit_tray_checked(), Some(true));
    rig.store.fail_settings.store(true, Ordering::SeqCst);
    assert!(!runtime.commit_auto_fit_toggle(false));
    assert_eq!(
        runtime.auto_fit_tray_checked(),
        Some(false),
        "保存失败也必须停止本次会话的写窗"
    );
    assert!(runtime.tray_refresh_snapshot().retry_disable);
    rig.store.fail_settings.store(false, Ordering::SeqCst);
    let guard = runtime.inner.auto_fit.lifecycle.lock().unwrap();
    runtime.request_disable_retry();
    runtime.request_disable_retry();
    drop(guard);
    runtime.stop_tray_toggles();
    assert!(!runtime.tray_refresh_snapshot().retry_disable);
    runtime.request_disable_retry();
    runtime.stop_tray_toggles();
    assert_eq!(
        runtime.auto_fit_tray_checked(),
        Some(false),
        "再点应重试保存关闭，不能意外重新开启"
    );
    assert_eq!(
        rig.store.get_settings().unwrap().auto_fit_onboarding,
        wm_store::AutoFitOnboarding::KeptOff
    );
}

#[test]
fn onboarding_queued_disable_and_failed_save_survive_exit() {
    use std::sync::{atomic::Ordering, mpsc};
    use wm_store::AutoFitOnboarding::{Enabled, KeptOff};
    for queued in [true, false] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
        runtime.set_auto_fit_authorized(false);
        let path = std::env::temp_dir().join(format!(
            "awm-280-{}-{queued}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        *rig.store.inner.lock().unwrap() = Some(SettingsStore::open(&path).unwrap());
        rig.store
            .set_settings(AppSettings {
                auto_fit_onboarding: Enabled,
                ..AppSettings::default()
            })
            .unwrap();
        assert!(!runtime.begin_user_session(false));
        assert_eq!(runtime.auto_fit_tray_checked(), Some(true));
        if !queued {
            rig.store.fail_settings.store(true, Ordering::SeqCst);
            assert!(!runtime.commit_auto_fit_toggle(false));
            rig.store.fail_settings.store(false, Ordering::SeqCst);
        }
        let guard = runtime.inner.auto_fit.lifecycle.lock().unwrap();
        if queued {
            runtime.request_auto_fit_toggle();
        }
        let (tx, rx) = mpsc::channel();
        runtime.request_shutdown(move || tx.send(()).unwrap());
        drop(guard);
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
        let saved = SettingsStore::open(&path).unwrap().get_settings().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            saved.auto_fit_onboarding, KeptOff,
            "退出不能遗失关闭意图，queued={queued}"
        );
    }
}

#[test]
fn onboarding_early_open_is_deferred_and_read_failure_allows_retry() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    runtime.set_auto_fit_authorized(false);
    assert!(!runtime.can_open_main_now());
    assert!(!runtime.can_open_main_now());
    let mut db = rig.store.inner.lock().unwrap().take().unwrap();
    assert!(
        runtime.begin_user_session(false),
        "读取失败后允许用户在主窗重试"
    );
    assert!(runtime.finish_menu_setup());
    assert!(!runtime.finish_menu_setup());
    assert!(runtime.can_open_main_now());
    assert_eq!(runtime.auto_fit_tray_checked(), None);
    db.set_settings(AppSettings {
        auto_fit_onboarding: wm_store::AutoFitOnboarding::Enabled,
        ..AppSettings::default()
    })
    .unwrap();
    *rig.store.inner.lock().unwrap() = Some(db);
    runtime.read_main_settings().unwrap();
    assert_eq!(
        runtime.auto_fit_tray_checked(),
        Some(false),
        "恢复时只允许手动打开，不能由查询触发写窗"
    );
}

#[test]
fn window_id_registry_is_opaque_monotonic_and_stable() {
    use super::super::window_ids::WindowIdRegistry;
    let mut registry = WindowIdRegistry::<FakeIdentity>::new();
    assert_eq!(registry.id_for(&FakeIdentity(424242)), "w_1");
    assert_eq!(
        registry.id_for(&FakeIdentity(424242)),
        "w_1",
        "同一窗口稳定"
    );
    assert_eq!(
        registry.id_for(&FakeIdentity(99)),
        "w_2",
        "单调递增、不复用"
    );
    assert_eq!(registry.lookup(&FakeIdentity(7)), None, "查询不分配");
}
