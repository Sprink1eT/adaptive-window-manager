use wm_core::tray::{
    build_tray_presentation, ExitCoordinator, ExitDecision, ExitTrigger, TrayIconKind,
    TrayLaunchMode, TrayMenuAction, TrayMenuItem, TrayRuntimeInputs, LABEL_OPEN_MAIN, LABEL_PAUSE,
    LABEL_QUIT, LABEL_RESUME, LABEL_UNDO, MENU_ID_OPEN_MAIN, MENU_ID_QUIT, MENU_ID_TOGGLE_PAUSE,
    MENU_ID_UNDO, TOOLTIP_ACTIVE, TOOLTIP_PAUSED,
};

fn action_of(item: &TrayMenuItem) -> TrayMenuAction {
    item.action
}

#[test]
fn all_sixteen_input_combinations_satisfy_invariants() {
    let mut combinations = 0;
    for mode in [TrayLaunchMode::Normal, TrayLaunchMode::AcceptanceDemo] {
        for has_pauseable_feature in [false, true] {
            for paused in [false, true] {
                for can_undo in [false, true] {
                    combinations += 1;
                    let inputs = TrayRuntimeInputs {
                        mode,
                        has_pauseable_feature,
                        paused,
                        can_undo,
                    };
                    let presentation = build_tray_presentation(inputs);
                    let effective_paused = has_pauseable_feature && paused;
                    let show_undo = mode == TrayLaunchMode::AcceptanceDemo && can_undo;

                    // 精确期望序列：撤销（可选）→ 暂停/恢复（可选）→ 打开适窗 → 退出。
                    let mut expected_actions = Vec::new();
                    if show_undo {
                        expected_actions.push(TrayMenuAction::UndoLast);
                    }
                    if has_pauseable_feature {
                        expected_actions.push(TrayMenuAction::TogglePause);
                    }
                    expected_actions.push(TrayMenuAction::OpenMain);
                    expected_actions.push(TrayMenuAction::Quit);
                    let actual_actions: Vec<_> = presentation.items.iter().map(action_of).collect();
                    assert_eq!(actual_actions, expected_actions, "{inputs:?}");

                    // 倒数第二项恒为打开适窗且文案正确，末项恒为退出，全部项都可用。
                    let open_main = presentation.items[presentation.items.len() - 2];
                    assert_eq!(open_main.action, TrayMenuAction::OpenMain, "{inputs:?}");
                    assert_eq!(open_main.label, LABEL_OPEN_MAIN, "{inputs:?}");
                    assert!(open_main.enabled, "{inputs:?}");
                    let last = presentation.items.last().expect("至少有退出项");
                    assert_eq!(last.action, TrayMenuAction::Quit, "{inputs:?}");
                    assert_eq!(last.label, LABEL_QUIT, "{inputs:?}");
                    assert!(last.enabled, "{inputs:?}");
                    assert!(
                        presentation.items.iter().all(|item| item.enabled),
                        "全部生成项必须可用: {inputs:?}"
                    );
                    // 绝不生成「一键适配」入口。
                    assert!(
                        presentation
                            .items
                            .iter()
                            .all(|item| item.label != "一键适配"),
                        "{inputs:?}"
                    );

                    // 普通模式永不出现撤销项（即使误传 can_undo == true）。
                    if mode == TrayLaunchMode::Normal {
                        assert!(
                            !presentation
                                .items
                                .iter()
                                .any(|item| item.action == TrayMenuAction::UndoLast),
                            "普通启动不应出现撤销项: {inputs:?}"
                        );
                    }
                    // 验收模式 + 可撤销时，撤销项在首位且文案正确。
                    if show_undo {
                        let first = &presentation.items[0];
                        assert_eq!(first.action, TrayMenuAction::UndoLast, "{inputs:?}");
                        assert_eq!(first.label, LABEL_UNDO, "{inputs:?}");
                    }

                    // 无可暂停功能时永不出现暂停项，且图标/tooltip 恒为活跃态
                    // （即使 paused 被错误传 true，也不能呈现暂停态撕裂）。
                    if !has_pauseable_feature {
                        assert!(
                            !presentation
                                .items
                                .iter()
                                .any(|item| item.action == TrayMenuAction::TogglePause),
                            "{inputs:?}"
                        );
                    }
                    if has_pauseable_feature {
                        let toggle = presentation
                            .items
                            .iter()
                            .find(|item| item.action == TrayMenuAction::TogglePause)
                            .expect("有可暂停功能必须有暂停项");
                        assert_eq!(
                            toggle.label,
                            if paused { LABEL_RESUME } else { LABEL_PAUSE },
                            "{inputs:?}"
                        );
                    }

                    // 有效暂停态才切暂停图标与暂停 tooltip，其余恒为活跃态。
                    assert_eq!(
                        presentation.is_effectively_paused(),
                        effective_paused,
                        "{inputs:?}"
                    );
                    if effective_paused {
                        assert_eq!(presentation.icon, TrayIconKind::Paused, "{inputs:?}");
                        assert_eq!(presentation.tooltip, TOOLTIP_PAUSED, "{inputs:?}");
                    } else {
                        assert_eq!(presentation.icon, TrayIconKind::Active, "{inputs:?}");
                        assert_eq!(presentation.tooltip, TOOLTIP_ACTIVE, "{inputs:?}");
                    }
                }
            }
        }
    }
    assert_eq!(combinations, 16);
}

#[test]
fn paused_without_pauseable_feature_never_presents_paused() {
    // 状态撕裂反例：无可暂停功能却传 paused == true，仍是活跃态且无恢复按钮可言。
    let presentation = build_tray_presentation(TrayRuntimeInputs {
        mode: TrayLaunchMode::Normal,
        has_pauseable_feature: false,
        paused: true,
        can_undo: true,
    });
    assert!(!presentation.is_effectively_paused());
    assert_eq!(presentation.icon, TrayIconKind::Active);
    assert_eq!(presentation.tooltip, TOOLTIP_ACTIVE);
    assert_eq!(presentation.items.len(), 2, "仅剩打开适窗 + 退出");
    assert_eq!(presentation.items[0].action, TrayMenuAction::OpenMain);
    assert_eq!(presentation.items[1].action, TrayMenuAction::Quit);
}

#[test]
fn constants_and_menu_action_id_round_trip() {
    assert_eq!(TOOLTIP_ACTIVE, "自适应窗口管理器");
    assert_eq!(TOOLTIP_PAUSED, "自适应窗口管理器（已暂停）");
    assert_eq!(MENU_ID_UNDO, "undo_last");
    assert_eq!(MENU_ID_TOGGLE_PAUSE, "toggle_pause");
    assert_eq!(MENU_ID_OPEN_MAIN, "open_main");
    assert_eq!(MENU_ID_QUIT, "quit");
    assert_eq!(LABEL_UNDO, "撤销上一步");
    assert_eq!(LABEL_PAUSE, "暂停");
    assert_eq!(LABEL_RESUME, "恢复");
    assert_eq!(LABEL_OPEN_MAIN, "打开适窗");
    assert_eq!(LABEL_QUIT, "退出");

    for (action, id) in [
        (TrayMenuAction::UndoLast, MENU_ID_UNDO),
        (TrayMenuAction::TogglePause, MENU_ID_TOGGLE_PAUSE),
        (TrayMenuAction::OpenMain, MENU_ID_OPEN_MAIN),
        (TrayMenuAction::Quit, MENU_ID_QUIT),
    ] {
        assert_eq!(action.id(), id);
        assert_eq!(TrayMenuAction::from_id(id), Some(action));
        assert_eq!(TrayMenuAction::from_id(action.id()), Some(action));
    }
}

#[test]
fn unknown_menu_id_returns_none() {
    for id in [
        "",
        "QUIT",
        "Quit",
        "quit ",
        " quit",
        "undo",
        "toggle",
        "一键适配",
    ] {
        assert_eq!(TrayMenuAction::from_id(id), None, "{id:?}");
    }
}

#[test]
fn manual_exit_first_locks_zero_against_late_timeout() {
    let mut coordinator = ExitCoordinator::new();
    assert!(!coordinator.is_exiting());
    assert_eq!(coordinator.exit_code(), None);

    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayMenu),
        ExitDecision::BeginExit { exit_code: 0 }
    );
    assert!(coordinator.is_exiting());
    assert_eq!(coordinator.exit_code(), Some(0));

    // 用户已主动退出后注册超时才到达：不得篡改已锁定的退出码 0。
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayRegistrationTimeout),
        ExitDecision::AlreadyExiting
    );
    assert_eq!(coordinator.exit_code(), Some(0));
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayInitFailed),
        ExitDecision::AlreadyExiting
    );
    assert_eq!(coordinator.exit_code(), Some(0));
}

#[test]
fn timeout_first_locks_one_against_later_manual_exit() {
    let mut coordinator = ExitCoordinator::new();
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayRegistrationTimeout),
        ExitDecision::BeginExit { exit_code: 1 }
    );
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayMenu),
        ExitDecision::AlreadyExiting
    );
    assert!(coordinator.is_exiting());
    assert_eq!(coordinator.exit_code(), Some(1));
}

#[test]
fn init_failure_first_locks_one() {
    let mut coordinator = ExitCoordinator::default();
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayInitFailed),
        ExitDecision::BeginExit { exit_code: 1 }
    );
    assert_eq!(
        coordinator.request_exit(ExitTrigger::TrayMenu),
        ExitDecision::AlreadyExiting
    );
    assert_eq!(coordinator.exit_code(), Some(1));
}

#[test]
fn repeated_manual_exit_begins_exit_only_once() {
    let mut coordinator = ExitCoordinator::new();
    let mut begin_count = 0;
    for _ in 0..3 {
        if matches!(
            coordinator.request_exit(ExitTrigger::TrayMenu),
            ExitDecision::BeginExit { exit_code: 0 }
        ) {
            begin_count += 1;
        }
    }
    assert_eq!(begin_count, 1);
    assert_eq!(coordinator.exit_code(), Some(0));
}
