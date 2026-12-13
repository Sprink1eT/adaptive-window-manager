use std::collections::BTreeMap;

use wm_core::hotkey::{
    default_bindings, find_conflict, find_conflicts, plan_rebind, reset_target, BindingTable,
    HotkeyCombo, HotkeyError, RebindError, RebindStep, RESERVED_COMBOS,
};

fn combo(text: &str) -> HotkeyCombo {
    HotkeyCombo::parse(text).unwrap_or_else(|e| panic!("{text:?} 应可解析: {e}"))
}

fn table(pairs: &[(&str, &str)]) -> BindingTable {
    pairs
        .iter()
        .map(|(a, t)| ((*a).to_string(), combo(t)))
        .collect()
}

fn error_kind(error: &HotkeyError) -> &'static str {
    match error {
        HotkeyError::Empty => "empty",
        HotkeyError::EmptyToken(_) => "empty_token",
        HotkeyError::DuplicateModifier(_) => "duplicate_modifier",
        HotkeyError::UnsupportedKey(_) => "unsupported_key",
        HotkeyError::MultiplePrimaryKeys(_) => "multiple_primary_keys",
        HotkeyError::MissingPrimaryKey(_) => "missing_primary_key",
        HotkeyError::MissingModifier(_) => "missing_modifier",
        HotkeyError::NotPersistent(_) => "not_persistent",
        HotkeyError::UnknownModifierBits(_) => "unknown_modifier_bits",
        HotkeyError::UnsupportedVirtualKey(_) => "unsupported_virtual_key",
    }
}

fn verify_cases(cases: &serde_json::Value) {
    let valid = cases["valid"].as_array().unwrap();
    let invalid = cases["invalid"].as_array().unwrap();
    let persistent = cases["persistent"].as_array().unwrap();
    let format = cases["format"].as_array().unwrap();
    let defaults = cases["defaults"].as_object().unwrap();
    // 写死的总数与 Python 侧双查：删任何一条都会在这里先炸。
    assert_eq!(valid.len(), 33);
    assert_eq!(invalid.len(), 22);
    assert_eq!(persistent.len(), 8);
    assert_eq!(format.len(), 31);
    assert_eq!(defaults.len(), 10);

    for case in valid {
        let input = case["input"].as_str().unwrap();
        let parsed = if case["allow_no_modifier"].as_bool().unwrap() {
            HotkeyCombo::parse_allow_no_modifier(input)
        } else {
            HotkeyCombo::parse(input)
        };
        let parsed = parsed.unwrap_or_else(|e| panic!("{input:?} 应可解析: {e}"));
        assert_eq!(
            parsed.modifiers(),
            case["modifiers"].as_u64().unwrap() as u8,
            "{input}"
        );
        assert_eq!(parsed.vk(), case["vk"].as_u64().unwrap() as u16, "{input}");
    }
    for case in invalid {
        let input = case["input"].as_str().unwrap();
        let parsed = if case["allow_no_modifier"].as_bool().unwrap() {
            HotkeyCombo::parse_allow_no_modifier(input)
        } else {
            HotkeyCombo::parse(input)
        };
        let error = parsed.unwrap_err();
        assert_eq!(
            error_kind(&error),
            case["error"].as_str().unwrap(),
            "{input}"
        );
    }
    for case in persistent {
        let input = case["input"].as_str().unwrap();
        let want = case["persistent"].as_bool().unwrap();
        let result = HotkeyCombo::parse_persistent(input);
        assert_eq!(result.is_ok(), want, "{input}");
        if !want {
            if let Ok(parsed) = HotkeyCombo::parse(input) {
                assert!(!parsed.is_persistent(), "{input}");
                assert_eq!(
                    result.unwrap_err(),
                    HotkeyError::NotPersistent(input.to_string())
                );
            }
        }
    }
    for case in format {
        let built = HotkeyCombo::new(
            case["modifiers"].as_u64().unwrap() as u8,
            case["vk"].as_u64().unwrap() as u16,
        )
        .unwrap();
        let want = case["text"].as_str().map(str::to_string);
        assert_eq!(built.format_75_safe(), want, "{built:?}");
        // 全量规范字符串必须能往返（含旧 format_combo 返回 None 的组合）。
        let roundtrip = HotkeyCombo::parse_allow_no_modifier(&built.to_config_string()).unwrap();
        assert_eq!(roundtrip, built, "{built:?}");
    }
    let bindings = default_bindings();
    assert_eq!(bindings.len(), defaults.len());
    for (action, combo) in &bindings {
        assert_eq!(
            combo.to_config_string(),
            defaults[action].as_str().unwrap(),
            "{action}"
        );
    }
}

#[test]
fn shared_python_fixtures() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/hotkey.json")).unwrap();
    verify_cases(&cases);
}

#[test]
fn truncated_fixture_is_rejected() {
    let mut fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/hotkey.json")).unwrap();
    fixture["valid"].as_array_mut().unwrap().truncate(1);
    assert!(std::panic::catch_unwind(|| verify_cases(&fixture)).is_err());
}

#[test]
fn deleted_format_entry_is_rejected() {
    let mut fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/hotkey.json")).unwrap();
    fixture["format"].as_array_mut().unwrap().pop();
    assert!(std::panic::catch_unwind(|| verify_cases(&fixture)).is_err());
}

/// 在 fake 注册表上执行计划：注册已被占用（含外部注入的 fail_combo）即在该步失败，
/// 返回失败步下标。用于证明互换/循环计划不自撞、回滚能回到原状态。
fn run_steps(
    state: &mut BindingTable,
    steps: &[RebindStep],
    fail_combo: Option<HotkeyCombo>,
) -> Option<usize> {
    for (index, step) in steps.iter().enumerate() {
        match step {
            RebindStep::Unregister { action, .. } => {
                state.remove(action);
            }
            RebindStep::Register { action, combo } => {
                if Some(*combo) == fail_combo || state.values().any(|held| held == combo) {
                    return Some(index);
                }
                state.insert(action.clone(), *combo);
            }
        }
    }
    None
}

#[test]
fn normalization_makes_spellings_equal() {
    let base = combo("Ctrl+Alt+F");
    for spelling in [
        "alt+ctrl+f",
        "Control+Alt+F",
        "  Alt + Ctrl + f  ",
        "LCtrl+RAlt+F",
    ] {
        assert_eq!(combo(spelling), base, "{spelling}");
    }
    // 左右折叠后重复同样拒绝。
    assert_eq!(
        HotkeyCombo::parse("Ctrl+LCtrl+F").unwrap_err(),
        HotkeyError::DuplicateModifier("LCtrl".to_string())
    );
    assert_eq!(combo("ctrl+space").to_config_string(), "Ctrl+Space");
    assert_eq!(combo("Meta+Alt+F1").to_config_string(), "Alt+Win+F1");
    let bare = HotkeyCombo::parse_allow_no_modifier("Esc").unwrap();
    assert_eq!(bare.to_config_string(), "Esc");
    assert_eq!(bare.format_75_safe(), None);
    assert!(!bare.is_persistent());
    assert_eq!(
        bare.register_modifiers(false),
        wm_core::hotkey::MOD_NOREPEAT
    );
    assert_eq!(base.register_modifiers(true), u16::from(base.modifiers()));
}

#[test]
fn swap_two_actions_unregisters_first() {
    let current = table(&[("fit", "Ctrl+Alt+S"), ("save", "Ctrl+Alt+F")]);
    let target = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    let plan = plan_rebind(&current, &target, RESERVED_COMBOS).unwrap();
    let kinds: Vec<bool> = plan.steps().iter().map(RebindStep::is_register).collect();
    assert_eq!(kinds, [false, false, true, true]);
    let mut state = current.clone();
    assert_eq!(run_steps(&mut state, plan.steps(), None), None);
    assert_eq!(state, target);
}

#[test]
fn three_action_cycle_rotation() {
    let current = table(&[
        ("a", "Ctrl+Alt+A"),
        ("b", "Ctrl+Alt+B"),
        ("c", "Ctrl+Alt+C"),
    ]);
    let target = table(&[
        ("a", "Ctrl+Alt+B"),
        ("b", "Ctrl+Alt+C"),
        ("c", "Ctrl+Alt+A"),
    ]);
    let plan = plan_rebind(&current, &target, RESERVED_COMBOS).unwrap();
    assert_eq!(plan.changed_actions(), ["a", "b", "c"]);
    let mut state = current.clone();
    assert_eq!(run_steps(&mut state, plan.steps(), None), None);
    assert_eq!(state, target);
}

#[test]
fn target_duplicate_after_normalization_is_rejected() {
    let current = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    let target = table(&[("fit", "Ctrl+Alt+F"), ("save", "alt+control+f")]);
    let error = plan_rebind(&current, &target, RESERVED_COMBOS).unwrap_err();
    match error {
        RebindError::TargetDuplicates(groups) => {
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].actions, ["fit", "save"]);
            assert_eq!(groups[0].combo, combo("Ctrl+Alt+F"));
        }
        other => panic!("应为目标重复错误，实际 {other:?}"),
    }
}

#[test]
fn mid_register_failure_rolls_back_to_original() {
    let current = table(&[("fit", "Ctrl+Alt+S"), ("save", "Ctrl+Alt+F")]);
    let target = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    let plan = plan_rebind(&current, &target, RESERVED_COMBOS).unwrap();
    // 第二个注册（save ← Ctrl+Alt+S）被外部占用：在该步失败。
    let blocked = combo("Ctrl+Alt+S");
    let mut state = current.clone();
    let failed_at = run_steps(&mut state, plan.steps(), Some(blocked)).expect("应在中途失败");
    let rollback = plan.rollback_steps(failed_at);
    assert_eq!(run_steps(&mut state, &rollback, None), None);
    assert_eq!(state, current);
}

#[test]
fn failure_during_unregister_phase_keeps_originals() {
    let current = table(&[("fit", "Ctrl+Alt+S"), ("save", "Ctrl+Alt+F")]);
    let target = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    let plan = plan_rebind(&current, &target, RESERVED_COMBOS).unwrap();
    let mut state = current.clone();
    // 只完成了第一步注销就“失败”：回滚应只补回已注销者的原键。
    assert_eq!(run_steps(&mut state, &plan.steps()[..1], None), None);
    let rollback = plan.rollback_steps(1);
    assert_eq!(run_steps(&mut state, &rollback, None), None);
    assert_eq!(state, current);
}

#[test]
fn add_and_remove_actions_plan_and_rollback() {
    let current = table(&[("fit", "Ctrl+Alt+F")]);
    let added = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    let plan = plan_rebind(&current, &added, RESERVED_COMBOS).unwrap();
    assert_eq!(plan.steps().len(), 1);
    assert!(plan.steps()[0].is_register());
    assert_eq!(
        plan.rollback_steps(1),
        [RebindStep::Unregister {
            action: "save".to_string(),
            combo: combo("Ctrl+Alt+S")
        }]
    );

    let removed = table(&[("fit", "Ctrl+Alt+F")]);
    let back = plan_rebind(&added, &removed, RESERVED_COMBOS).unwrap();
    assert_eq!(
        back.rollback_steps(1),
        [RebindStep::Register {
            action: "save".to_string(),
            combo: combo("Ctrl+Alt+S")
        }]
    );
    let mut state = added.clone();
    assert_eq!(run_steps(&mut state, back.steps(), None), None);
    assert_eq!(run_steps(&mut state, &back.rollback_steps(1), None), None);
    assert_eq!(state, added);
}

#[test]
fn unchanged_table_produces_empty_plan() {
    let current = default_bindings();
    let plan = plan_rebind(&current, &current, RESERVED_COMBOS).unwrap();
    assert!(plan.steps().is_empty());
    assert!(plan.rollback_steps(0).is_empty());
    assert!(plan.rollback_steps(99).is_empty());
}

#[test]
fn reserved_combo_conflicts_and_rejects_target() {
    let bindings = table(&[("fit", "Win+L"), ("save", "Ctrl+Alt+S")]);
    let report = find_conflicts(&bindings, RESERVED_COMBOS);
    assert!(report.internal_duplicates.is_empty());
    assert_eq!(report.reserved.len(), 1);
    assert_eq!(report.reserved[0].action, "fit");
    let error = plan_rebind(&bindings, &bindings, RESERVED_COMBOS).unwrap_err();
    assert!(matches!(error, RebindError::TargetReserved(_)));
}

#[test]
fn find_conflict_respects_ignore() {
    let bindings = table(&[("fit", "Ctrl+Alt+F"), ("save", "Ctrl+Alt+S")]);
    assert_eq!(
        find_conflict(&combo("Ctrl+Alt+F"), &bindings, None).as_deref(),
        Some("fit")
    );
    assert_eq!(
        find_conflict(&combo("Ctrl+Alt+F"), &bindings, Some("fit")),
        None
    );
    assert_eq!(find_conflict(&combo("Ctrl+Alt+Z"), &bindings, None), None);
}

#[test]
fn reset_target_restores_defaults_only_for_named() {
    let mut current = default_bindings();
    current.insert("fit".to_string(), combo("Ctrl+Alt+G"));
    current.insert("save".to_string(), combo("Ctrl+Alt+H"));
    let partial = reset_target(&current, Some(&["fit"]));
    assert_eq!(partial["fit"], combo("Ctrl+Alt+F"));
    assert_eq!(partial["save"], combo("Ctrl+Alt+H"));
    let all = reset_target(&current, None);
    assert_eq!(all, default_bindings());
    // 未在册动作不凭空新增。
    let sparse = table(&[("fit", "Ctrl+Alt+G")]);
    assert_eq!(reset_target(&sparse, None).len(), 1);
    let plan = plan_rebind(&current, &all, RESERVED_COMBOS).unwrap();
    let mut state = current.clone();
    assert_eq!(run_steps(&mut state, plan.steps(), None), None);
    assert_eq!(state, all);
}

#[test]
fn conflicts_report_groups_normalized_duplicates() {
    let bindings = BTreeMap::from([
        ("fit".to_string(), combo("Ctrl+Alt+F")),
        ("save".to_string(), combo("alt+ctrl+f")),
        ("undo".to_string(), combo("Ctrl+Alt+Z")),
    ]);
    let report = find_conflicts(&bindings, RESERVED_COMBOS);
    assert!(!report.is_clean());
    assert_eq!(report.internal_duplicates.len(), 1);
    assert_eq!(report.internal_duplicates[0].actions, ["fit", "save"]);
}
