use wm_core::frame_geometry::Rect;
use wm_core::layout::overlap::{place_new_window, Window};
use wm_core::layout::region_evidence::{
    decide_new_window_placement as decide, EvidenceGap as Gap, EvidenceStatus,
    InvalidInputReason as Invalid, PlacementDecision as Decision, RegionEvidence as Ev,
    RegionKind as Kind, WindowEvidence, WindowRole as Role,
};

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn verified(w: Window) -> WindowEvidence<'static> {
    WindowEvidence::verified(w.frame, w.title, w.focus)
}

fn with_region<'a>(w: Window, kind: Kind, ev: Ev<'a>) -> WindowEvidence<'a> {
    match kind {
        Kind::Title => WindowEvidence {
            title: ev,
            ..verified(w)
        },
        Kind::Focus => WindowEvidence {
            focus: ev,
            ..verified(w)
        },
    }
}

fn with_frame(w: Window, frame: Rect) -> WindowEvidence<'static> {
    WindowEvidence {
        frame,
        ..verified(w)
    }
}

fn with_status(w: Window, status: EvidenceStatus) -> WindowEvidence<'static> {
    WindowEvidence {
        status,
        ..verified(w)
    }
}

fn win(frame: Rect, title: Rect, focus: Rect) -> Window {
    Window {
        frame,
        title,
        focus,
    }
}

/// 复用 #341 `tests/overlap.rs` 中已知可以错开的横屏窗口对。
fn landscape_341() -> (Rect, Window, Window) {
    let existing = win(
        rect(80, 160, 880, 680),
        rect(32, 0, 160, 36),
        rect(30, 64, 626, 570),
    );
    let incoming = win(
        rect(380, 166, 640, 660),
        rect(20, 0, 160, 36),
        rect(220, 60, 380, 560),
    );
    (rect(0, 0, 1440, 900), existing, incoming)
}

/// 复用 #341 `tests/overlap.rs` 的竖屏窗口对。
fn portrait_341() -> (Rect, Window, Window) {
    let existing = win(
        rect(55, 50, 570, 620),
        rect(40, 8, 180, 32),
        rect(20, 50, 490, 360),
    );
    let incoming = win(
        rect(222, 312, 490, 530),
        rect(380, 4, 96, 32),
        rect(24, 168, 410, 290),
    );
    (rect(0, 0, 820, 1060), existing, incoming)
}

fn mirror_x(r: Rect, span: i32) -> Rect {
    Rect {
        x: span - r.x - r.width,
        ..r
    }
}

fn mirror_window_x(w: Window, work_width: i32) -> Window {
    win(
        mirror_x(w.frame, work_width),
        mirror_x(w.title, w.frame.width),
        mirror_x(w.focus, w.frame.width),
    )
}

fn mirror_y(r: Rect, span: i32) -> Rect {
    Rect {
        y: span - r.y - r.height,
        ..r
    }
}

fn mirror_window_y(w: Window, work_height: i32) -> Window {
    win(
        mirror_y(w.frame, work_height),
        mirror_y(w.title, w.frame.height),
        mirror_y(w.focus, w.frame.height),
    )
}

fn insufficient(window: Role, gap: Gap) -> Decision {
    Decision::InsufficientEvidence { window, gap }
}

fn assert_degraded_both_sides(
    work: Rect,
    existing: Window,
    incoming: Window,
    degraded: Ev<'_>,
    expected_gap: fn(Kind) -> Gap,
    ctx: &str,
) {
    for kind in [Kind::Title, Kind::Focus] {
        let e = with_region(existing, kind, degraded);
        let i = with_region(incoming, kind, degraded);
        assert_eq!(
            decide(work, e, verified(incoming)),
            insufficient(Role::Existing, expected_gap(kind)),
            "{ctx}: existing {kind:?}"
        );
        assert_eq!(
            decide(work, verified(existing), i),
            insufficient(Role::Incoming, expected_gap(kind)),
            "{ctx}: incoming {kind:?}"
        );
    }
}

fn assert_window_invalidated(work: Rect, first: Window, second: Window) {
    // 整窗证据失效时，即使旧快照仍残留已核实矩形（乃至已过期的越界尺寸），仍报证据不足。
    let stale_out = rect(0, 0, first.frame.width + 50, first.frame.height + 50);
    for stale_first in [
        with_status(first, EvidenceStatus::Invalidated),
        WindowEvidence {
            status: EvidenceStatus::Invalidated,
            focus: Ev::Verified(stale_out),
            ..verified(first)
        },
    ] {
        assert_eq!(
            decide(work, stale_first, verified(second)),
            insufficient(Role::Existing, Gap::WindowInvalidated)
        );
    }
    let stale_second = with_status(second, EvidenceStatus::Invalidated);
    assert_eq!(
        decide(work, verified(first), stale_second),
        insufficient(Role::Incoming, Gap::WindowInvalidated)
    );
}

#[test]
fn downgrading_verified_landscape_pair_to_unverified_container_refuses_to_move() {
    let (work, existing, incoming) = landscape_341();
    let expected = place_new_window(work, existing, incoming).unwrap();
    assert_eq!(expected, rect(740, 124, 640, 660));
    assert_eq!(
        decide(work, verified(existing), verified(incoming)),
        Decision::MoveTo(expected)
    );

    // 保持全部坐标不变，仅把任一侧的关注区或标题段从 Verified 降级为单一未核实容器；
    // 双方对调后仍拒绝给出移动目标或“已经合适”。
    for (first, second) in [(existing, incoming), (incoming, existing)] {
        for kind in [Kind::Title, Kind::Focus] {
            let pick = |w: Window| match kind {
                Kind::Title => [w.title],
                Kind::Focus => [w.focus],
            };
            let (first_only, second_only) = (pick(first), pick(second));
            let gap = Gap::UnverifiedContainerOnly(kind);
            let e = with_region(first, kind, Ev::UnverifiedCandidates(&first_only));
            let i = with_region(second, kind, Ev::UnverifiedCandidates(&second_only));
            assert_eq!(
                decide(work, e, verified(second)),
                insufficient(Role::Existing, gap)
            );
            assert_eq!(
                decide(work, verified(first), i),
                insufficient(Role::Incoming, gap)
            );
        }
    }
}

type GapCase<'a> = (&'static str, Ev<'a>, fn(Kind) -> Gap);

#[test]
fn missing_ambiguous_or_invalidated_evidence_refuses_placement_symmetrically() {
    let (work, existing, incoming) = landscape_341();
    let two = [rect(16, 60, 220, 220), rect(260, 60, 220, 220)];
    let cases: [GapCase<'_>; 5] = [
        ("missing", Ev::Missing, Gap::MissingRegion),
        ("empty", Ev::UnverifiedCandidates(&[]), Gap::MissingRegion),
        (
            "single",
            Ev::UnverifiedCandidates(&two[..1]),
            Gap::UnverifiedContainerOnly,
        ),
        (
            "multi",
            Ev::UnverifiedCandidates(&two),
            Gap::AmbiguousCandidates,
        ),
        ("invalidated", Ev::Invalidated, Gap::InvalidatedRegion),
    ];

    for (first, second) in [(existing, incoming), (incoming, existing)] {
        for (label, degraded, expected_gap) in cases {
            assert_degraded_both_sides(work, first, second, degraded, expected_gap, label);
        }
        assert_window_invalidated(work, first, second);
    }
}

#[test]
fn insufficient_evidence_never_claims_already_fits_even_when_native_position_is_clear() {
    let (work, existing, incoming) = landscape_341();
    let clear = Window {
        frame: rect(740, 124, 640, 660),
        ..incoming
    };
    assert_eq!(
        decide(work, verified(existing), verified(clear)),
        Decision::AlreadyFits
    );

    let single = [clear.focus];
    let ambiguous = [rect(20, 60, 180, 200), rect(220, 60, 380, 560)];
    let cases: [GapCase<'_>; 4] = [
        ("missing", Ev::Missing, Gap::MissingRegion),
        (
            "single",
            Ev::UnverifiedCandidates(&single),
            Gap::UnverifiedContainerOnly,
        ),
        (
            "ambiguous",
            Ev::UnverifiedCandidates(&ambiguous),
            Gap::AmbiguousCandidates,
        ),
        ("invalidated", Ev::Invalidated, Gap::InvalidatedRegion),
    ];
    // 即便原位在几何上已无遮挡，一旦任一侧缺少核实依据，也不能提示 AlreadyFits。
    for (label, degraded, expected_gap) in cases {
        assert_degraded_both_sides(work, existing, clear, degraded, expected_gap, label);
    }
    assert_window_invalidated(work, existing, clear);
}

#[test]
fn verified_positive_cases_match_overlap_solver_and_preserve_size_and_existing() {
    let (land_work, land_existing, land_incoming) = landscape_341();
    let (port_work, port_existing, port_incoming) = portrait_341();
    // 额外加入一组非 #341 的自定义几何，确保逻辑未针对样例坐标写死。
    let custom_work = rect(100, 50, 1600, 960);
    let custom_existing = Window {
        frame: rect(140, 130, 920, 740),
        title: rect(24, 0, 210, 34),
        focus: rect(40, 70, 520, 600),
    };
    let custom_incoming = Window {
        frame: rect(460, 180, 760, 700),
        title: rect(420, 0, 190, 34),
        focus: rect(300, 90, 410, 560),
    };

    for (work, existing, incoming) in [
        (land_work, land_existing, land_incoming),
        (
            land_work,
            mirror_window_x(land_existing, land_work.width),
            mirror_window_x(land_incoming, land_work.width),
        ),
        (port_work, port_existing, port_incoming),
        (custom_work, custom_existing, custom_incoming),
    ] {
        let solver_target = place_new_window(work, existing, incoming).unwrap();
        assert_ne!(solver_target, incoming.frame);

        let existing_ev = verified(existing);
        assert_eq!(
            decide(work, existing_ev, verified(incoming)),
            Decision::MoveTo(solver_target)
        );
        assert_eq!(solver_target.width, incoming.frame.width);
        assert_eq!(solver_target.height, incoming.frame.height);
        assert_eq!(existing_ev.frame, existing.frame);
        assert_eq!(
            decide(work, existing_ev, with_frame(incoming, solver_target)),
            Decision::AlreadyFits
        );
    }
}

#[test]
fn distinguishes_all_placement_outcomes_including_no_safe_placement() {
    let (work, existing, incoming) = landscape_341();
    let expected = place_new_window(work, existing, incoming).unwrap();

    assert_eq!(
        decide(work, verified(existing), verified(incoming)),
        Decision::MoveTo(expected)
    );
    assert_eq!(
        decide(work, verified(existing), with_frame(incoming, expected)),
        Decision::AlreadyFits
    );
    // 已有窗口占满工作区或工作区窄 1 像素时，合法但放不下。
    assert_eq!(
        decide(work, with_frame(existing, work), verified(incoming)),
        Decision::NoSafePlacement
    );
    assert_eq!(
        decide(
            rect(0, 0, 1379, 900),
            verified(existing),
            verified(incoming)
        ),
        Decision::NoSafePlacement
    );
    assert_eq!(
        decide(
            rect(0, 0, 1380, 900),
            verified(existing),
            verified(incoming)
        ),
        Decision::MoveTo(expected)
    );
    assert_eq!(
        decide(
            work,
            with_region(existing, Kind::Title, Ev::Missing),
            verified(incoming),
        ),
        insufficient(Role::Existing, Gap::MissingRegion(Kind::Title))
    );
    assert_eq!(
        decide(rect(0, 0, 0, 900), verified(existing), verified(incoming)),
        Decision::InvalidInput(Invalid::InvalidWorkArea)
    );
}

#[test]
fn rejects_out_of_bounds_invalid_size_and_i32_overflow_on_both_windows() {
    let (work, existing, incoming) = landscape_341();

    for invalid_work in [
        rect(0, 0, 0, 900),
        rect(0, 0, 1440, -1),
        rect(1, 0, i32::MAX, 900),
        rect(0, 1, 1440, i32::MAX),
    ] {
        assert_eq!(
            decide(invalid_work, verified(existing), verified(incoming)),
            Decision::InvalidInput(Invalid::InvalidWorkArea)
        );
    }

    for bad_frame in [
        rect(0, 0, 0, 660),
        rect(0, 0, 640, -10),
        rect(-1, 100, 640, 660),
        rect(801, 100, 640, 660),
        rect(1, 0, i32::MAX, 660),
        rect(0, 1, 640, i32::MAX),
    ] {
        assert_eq!(
            decide(work, with_frame(existing, bad_frame), verified(incoming)),
            Decision::InvalidInput(Invalid::InvalidWindowFrame(Role::Existing))
        );
        assert_eq!(
            decide(work, verified(existing), with_frame(incoming, bad_frame)),
            Decision::InvalidInput(Invalid::InvalidWindowFrame(Role::Incoming))
        );
    }

    for bad in [
        rect(0, 0, 0, 30),
        rect(0, 0, 30, -1),
        rect(-1, 4, 10, 10),
        rect(600, 0, 41, 12),
        rect(0, 650, 20, 11),
        rect(1, 1, i32::MAX, 20),
        rect(1, 1, 20, i32::MAX),
    ] {
        // 已有窗口更大（880x680），对超出右/下边缘的两个样本同步放大以校验主窗。
        let bad_existing = match (bad.x, bad.y) {
            (600, _) => rect(850, 0, 31, 12),
            (_, 650) => rect(0, 670, 20, 11),
            _ => bad,
        };
        for kind in [Kind::Title, Kind::Focus] {
            assert_eq!(
                decide(
                    work,
                    verified(existing),
                    with_region(incoming, kind, Ev::Verified(bad))
                ),
                Decision::InvalidInput(Invalid::InvalidVerifiedRegion {
                    window: Role::Incoming,
                    region: kind,
                })
            );
            assert_eq!(
                decide(
                    work,
                    with_region(existing, kind, Ev::Verified(bad_existing)),
                    verified(incoming),
                ),
                Decision::InvalidInput(Invalid::InvalidVerifiedRegion {
                    window: Role::Existing,
                    region: kind,
                })
            );
        }
    }

    // 即使另一块区域缺失，当前窗口内标记为 Verified 的溢出矩形也须先报输入无效。
    assert_eq!(
        decide(
            work,
            WindowEvidence {
                title: Ev::Missing,
                focus: Ev::Verified(rect(1, 1, 2, i32::MAX)),
                ..verified(existing)
            },
            verified(incoming),
        ),
        Decision::InvalidInput(Invalid::InvalidVerifiedRegion {
            window: Role::Existing,
            region: Kind::Focus,
        })
    );

    // 贴近 i32::MIN 与 i32::MAX 的合法坐标仍须无溢出且与原求解器一致。
    for (x, y) in [
        (i32::MIN, -1000),
        (i32::MAX - work.width, i32::MAX - work.height),
    ] {
        let sw = rect(x, y, work.width, work.height);
        let se = Window {
            frame: rect(x + 80, y + 160, 880, 680),
            ..existing
        };
        let si = Window {
            frame: rect(x + 380, y + 166, 640, 660),
            ..incoming
        };
        assert_eq!(
            decide(sw, verified(se), verified(si)),
            Decision::MoveTo(place_new_window(sw, se, si).unwrap())
        );
    }
}

#[test]
fn candidate_order_invariance_across_landscape_mirrored_and_portrait_layouts() {
    // 方向 1：自定义横屏（左主右新）及其水平镜像（右主左新）。
    let land_work = rect(0, 0, 1600, 960);
    let land_existing = Window {
        frame: rect(60, 120, 900, 720),
        title: rect(30, 0, 200, 36),
        focus: rect(40, 80, 500, 560),
    };
    let land_incoming = Window {
        frame: rect(360, 160, 740, 680),
        title: rect(260, 0, 180, 36),
        focus: rect(320, 70, 380, 540),
    };
    let land_cands = [
        rect(320, 70, 380, 540),
        rect(140, 70, 380, 540),
        rect(220, 160, 320, 400),
    ];

    // 方向 2：自定义竖屏（上主下新）及其垂直镜像（下主上新）。
    let port_work = rect(0, 0, 900, 1440);
    let port_existing = Window {
        frame: rect(60, 80, 660, 760),
        title: rect(24, 0, 200, 36),
        focus: rect(30, 60, 560, 420),
    };
    let port_incoming = Window {
        frame: rect(140, 360, 540, 640),
        title: rect(360, 0, 160, 36),
        focus: rect(30, 280, 460, 300),
    };
    let port_cands = [
        rect(30, 280, 460, 300),
        rect(30, 60, 460, 300),
        rect(60, 160, 400, 260),
    ];

    let scenarios = [
        (
            "landscape_lr",
            land_work,
            land_existing,
            land_incoming,
            land_cands,
        ),
        (
            "landscape_rl_mirrored",
            land_work,
            mirror_window_x(land_existing, land_work.width),
            mirror_window_x(land_incoming, land_work.width),
            land_cands.map(|r| mirror_x(r, land_incoming.frame.width)),
        ),
        (
            "portrait_tb",
            port_work,
            port_existing,
            port_incoming,
            port_cands,
        ),
        (
            "portrait_bt_mirrored",
            port_work,
            mirror_window_y(port_existing, port_work.height),
            mirror_window_y(port_incoming, port_work.height),
            port_cands.map(|r| mirror_y(r, port_incoming.frame.height)),
        ),
    ];

    for (name, work, existing, incoming, [a, b, c]) in scenarios {
        // 先验证候选 a 与 b 若被明确核实会推出不同的 MoveTo 目标，证明确实存在选边分歧。
        let dec_a = decide(
            work,
            verified(existing),
            with_region(incoming, Kind::Focus, Ev::Verified(a)),
        );
        let dec_b = decide(
            work,
            verified(existing),
            with_region(incoming, Kind::Focus, Ev::Verified(b)),
        );
        assert!(
            matches!(dec_a, Decision::MoveTo(_))
                && matches!(dec_b, Decision::MoveTo(_))
                && dec_a != dec_b,
            "{name}: verified a ({dec_a:?}) and b ({dec_b:?}) should yield distinct MoveTo targets"
        );

        let perms2 = [[a, b], [b, a]];
        let perms3 = [
            [a, b, c],
            [a, c, b],
            [b, a, c],
            [b, c, a],
            [c, a, b],
            [c, b, a],
        ];
        // 同一界面下，无论 2 个还是 3 个匿名候选以何种顺序交来、落在哪一侧或哪类区域，都不选边。
        for slice in perms2
            .iter()
            .map(|p| p.as_slice())
            .chain(perms3.iter().map(|p| p.as_slice()))
        {
            assert_degraded_both_sides(
                work,
                existing,
                incoming,
                Ev::UnverifiedCandidates(slice),
                Gap::AmbiguousCandidates,
                name,
            );
        }
    }
}
