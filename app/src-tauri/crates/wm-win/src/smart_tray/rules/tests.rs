use super::*;
fn sample() -> Layout {
    Layout {
        key: format!("app_{}", "1".repeat(32)),
        name: "daily.exe".into(),
        class: "MainWindow".into(),
        monitor: format!("mon_{}", "0".repeat(16)),
        area: [-1920, 0, 1920, 1040],
        frame: [-1650, 60, 1120, 840],
        dpi: 120,
    }
}

#[test]
fn existing_shared_host_rule_is_readable_but_never_grants_permission() {
    for name in ["ApplicationFrameHost.exe", "wwahost.exe"] {
        let t = Layout {
            name: name.into(),
            ..sample()
        };
        let rule = Rule::approved(&t, t.rect());
        assert!(rule.valid());
        assert!(!rule.matches(&t));
        assert!(!rule.allows(&t, t.rect()));
    }
}

#[test]
fn preserve_width_only_changes_opted_in_trial_and_comparison() {
    let mut t = Layout {
        dpi: 96,
        area: [0, 0, 1200, 1872],
        frame: [50, 136, 1100, 1600],
        ..sample()
    };
    let original = rect([270, 228, 660, 1272]);
    let trial = rect([50, 228, 1100, 1272]);
    assert_eq!(suggest(&t), Ok(original));
    assert_eq!(suggest_trial(&t, false), Ok(original));
    assert_eq!(suggest_trial(&t, true), Ok(trial));
    let rule = Rule::approved(&t, original);
    let note = rule.comparison(&t, original).unwrap();
    assert!(note.contains("少改宽高 1100 × 1272（超出授权）"));
    assert!(rule.allows(&t, original) && !rule.allows(&t, trial));

    // 贴边仍在工作区内。越界一像素则不再提供试调或对照。
    t.frame[1] = 0;
    assert_eq!(suggest_trial(&t, true), Ok(trial));
    t.frame[1] = -1;
    assert!(suggest(&t).is_err());
    assert!(suggest_trial(&t, false).is_err());
    assert!(suggest_trial(&t, true).is_err());
    assert_eq!(rule.comparison(&t, original), None);
}

#[test]
fn only_explicit_trials_reduce_size_changes_on_adjacent_openings() {
    // #401 的两扇窗只差 1 px。若自动判断也改用试调建议，旧授权会只命中第一扇。
    let mut t = Layout {
        dpi: 96,
        area: [0, 0, 1920, 1040],
        frame: [747, 28, 525, 878],
        ..sample()
    };
    let old = rect([346, 95, 1228, 790]);
    let trial = rect([529, 61, 862, 878]);
    let rule = Rule::approved(&t, trial);
    for (height, expected) in [(878, trial), (879, rect([529, 61, 861, 879]))] {
        t.frame[3] = height;
        assert_eq!(suggest_trial(&t, true), Ok(expected));
        assert_eq!(suggest_trial(&t, false), Ok(old));
        assert_eq!(suggest(&t), Ok(old));
        assert!(!rule.allows(&t, old));
        assert_eq!(rule.allows(&t, expected), height == 878);
    }
    t.frame = coords(trial);
    assert_eq!(suggest_trial(&t, true), Ok(trial));
    t.frame = [3, 3, trial.width, trial.height];
    let moved = suggest_trial(&t, true).unwrap();
    assert_ne!(moved, t.rect());
    assert_eq!(suggest(&t), Ok(moved));
    assert_eq!([moved.width, moved.height], rule.size);
}

#[test]
fn comparison_checks_each_suggestion_against_the_original_permission() {
    let mut t = Layout {
        dpi: 96,
        area: [0, 0, 1920, 1040],
        frame: [747, 28, 525, 878],
        ..sample()
    };
    let original = suggest(&t).unwrap();
    let trial = suggest_trial(&t, true).unwrap();
    for (approved, first, second) in [
        (original, "授权范围内", "超出授权"),
        (trial, "超出授权", "授权范围内"),
    ] {
        let mut rule = Rule::approved(&t, approved);
        let note = rule.comparison(&t, original).unwrap();
        let (a, b) = note.split_once("\r\n").unwrap();
        assert!(a.contains("525 × 878"));
        assert!(a.contains(&format!("原建议 1228 × 790（{first}）")));
        assert!(b.contains(&format!("少改宽高 862 × 878（{second}）")));
        assert!(b.contains("仅对照，不执行"));
        assert!(!note.contains(&t.name) && !note.contains(&t.class) && !note.contains(&t.key));
        rule.enabled = false;
        assert_eq!(rule.comparison(&t, original), None);
    }
    let rule = Rule::approved(&t, original);
    t.frame[3] += 1;
    assert!(rule.comparison(&t, original).unwrap().contains("861 × 879"));
    t.class = "OtherWindow".into();
    assert_eq!(rule.comparison(&t, original), None);
}

#[test]
fn comparison_explains_equal_suggestions() {
    let mut t = Layout {
        dpi: 96,
        area: [0, 0, 1440, 840],
        frame: [7, 73, 430, 748],
        ..sample()
    };
    let goal = suggest(&t).unwrap();
    let rule = Rule::approved(&t, goal);
    assert_ne!(t.frame[2], goal.width);
    let note = |t: &Layout| rule.comparison(t, suggest(t).unwrap()).unwrap();
    assert!(note(&t).contains("与原建议一致"));
    t.frame = coords(goal);
    assert!(note(&t).contains("保持原样"));
    t.frame = [3, 3, goal.width, goal.height];
    assert!(note(&t).contains("仅移动"));
}

#[test]
fn algorithm_decides_again_for_each_opening() {
    let small = Layout {
        frame: [-1860, 55, 360, 300],
        ..sample()
    };
    let goal = suggest(&small).unwrap();
    assert!(goal.width > 360);
    let rule = Rule::approved(&small, goal);
    assert!(rule.allows(&small, goal));
    let kept = Layout {
        frame: coords(goal),
        ..small.clone()
    };
    assert_eq!(suggest(&kept), Ok(goal));
    let corner = Layout {
        frame: [-1917, 3, goal.width, goal.height],
        ..small.clone()
    };
    let moved = suggest(&corner).unwrap();
    assert_ne!(moved, goal);
    assert_ne!(moved, corner.rect());
    assert_eq!((moved.width, moved.height), (goal.width, goal.height));
    assert!(rule.allows(&corner, moved));

    let other = Layout {
        area: [0, 0, 2560, 1400],
        frame: [30, 60, 360, 300],
        ..small.clone()
    };
    assert!(!small.same_context(&other));
    let fresh = suggest(&other).unwrap();
    assert_ne!(fresh.width, goal.width);
    assert!(!rule.allows(&other, fresh));
    assert!(!rule.allows(
        &Layout {
            dpi: 144,
            ..small.clone()
        },
        goal
    ));
    assert!(!rule.matches(&Layout {
        class: "Dialog".into(),
        ..small.clone()
    }));
    assert!(!rule.matches(&Layout {
        key: format!("app_{}", "2".repeat(32)),
        ..small.clone()
    }));
    assert!(!Rule {
        enabled: false,
        ..rule
    }
    .matches(&small));
}

#[test]
fn skipped_resize_compares_the_suggestion_with_the_approved_size() {
    // #392 的 224w 案例，固定当时两次建议，只检查状态说明，不锁定算法的打分。
    let t = Layout {
        area: [-1160, 80, 1160, 702],
        frame: [-1099, 279, 810, 356],
        dpi: 96,
        name: "很长的名字".repeat(40),
        ..sample()
    };
    let approved = rect([-951, 144, 742, 533]);
    let goal = rect([-998, 128, 835, 575]);
    let rule = Rule::approved(&t, approved);
    assert!(rule.matches(&t) && rule.allows(&t, approved) && !rule.allows(&t, goal));
    let note = rule.skipped_resize_note(&t, goal);
    assert!(note.contains("建议 835 × 575") && note.contains("已认可的 742 × 533"));
    assert!(!note.contains(&t.name));
    assert!(!note.contains("-1099") && !note.contains(&t.key));
    assert!(note.starts_with("未调整") && !note.contains('\n'));
}

#[test]
fn skipped_resize_names_the_changed_display_condition() {
    let mut t = sample();
    let goal = rect([-1700, 70, 1300, 800]);
    let rule = Rule::approved(&t, goal);
    let moved = Rect {
        x: -1600,
        ..t.rect()
    };
    let check = |layout: &Layout, reason: &str| {
        assert!(rule.matches(layout) && !rule.allows(layout, goal));
        assert!(rule.allows(layout, moved));
        let note = rule.skipped_resize_note(layout, goal);
        assert!(note.contains(reason) && !note.contains(&layout.monitor));
    };
    t.area[3] -= 40;
    check(&t, "工作区");
    t.dpi = 144;
    check(&t, "缩放");
    t.monitor = format!("mon_{}", "1".repeat(16));
    check(&t, "显示器");
}

#[test]
fn delayed_or_previously_open_windows_are_skipped() {
    assert!(fresh(20, 30, 60, 100));
    assert!(!fresh(31, 30, 60, 100));
    assert!(!fresh(20, 30, 60, 400));
    assert!(!fresh(20, 30, 1100, 1150));
}
#[test]
fn replacing_and_removing_rules_changes_only_the_explicit_list() {
    let dir = std::env::temp_dir().join(format!(
        "awm-memory-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let path = dir.join("memory.json");
    assert!(load(&path).unwrap().is_empty());
    let rule = Rule::approved(&sample(), suggest(&sample()).unwrap());
    save(&path, std::slice::from_ref(&rule)).unwrap();
    assert_eq!(load(&path).unwrap(), [rule]);
    save(&path, &[]).unwrap();
    assert!(load(&path).unwrap().is_empty());
    std::fs::write(&path, b"[{}]").unwrap();
    assert!(load(&path).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_file_ignores_stale_pid_tmp_and_supports_repeated_writes() {
    let dir = std::env::temp_dir().join(format!(
        "awm-save-tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("memory.json");
    let stale = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&stale, b"stale").unwrap();
    save_file(&path, b"first").unwrap();
    save_file(&path, b"second").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    std::fs::remove_dir_all(dir).unwrap();
}
