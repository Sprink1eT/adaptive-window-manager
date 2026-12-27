//! 只用合成输入的离线对照。没有询问窗口、读写规则或执行建议的入口。
use super::*;
use crate::smart_tray::scope;

#[derive(Debug, Default, PartialEq, Eq)]
struct Comparison {
    original: Option<Rect>,
    pinned: Option<Rect>,
    buffered: Option<Rect>,
    projected: Option<Rect>,
}

impl Comparison {
    fn preferred(&self) -> Option<Rect> {
        self.original.or(self.pinned).or(self.buffered)
    }

    // 只补回原本没有解的输入，原实验结果也不替换。
    fn with_projection(&self) -> Option<Rect> {
        self.preferred().or(self.projected)
    }
}

// 同一条回复对照两种解。先保住受阻轴，再看留够一成后是否还能少缩一点。
fn compare(
    layout: &Layout,
    outer: Rect,
    margins: FrameMargins,
    reply: &Reply,
) -> Option<Comparison> {
    let current = layout.rect();
    let goal = scope::proposal(layout).ok()?;
    let shrinking = strict(current, goal).is_some();
    if shrinking && reply.system.iter().any(|v| *v <= 0) {
        return None;
    }
    let permits = |r| {
        resolve(layout, r, Check::Reported, outer, margins, || {
            Ok(Reply { ..*reply })
        }) == Ok(Some(r))
    };
    if !shrinking || permits(goal) {
        return Some(Comparison {
            original: Some(goal),
            ..Default::default()
        });
    }
    // 分清上下限自相矛盾和原建议不合适。只对后者尝试重算。
    if outer_for_visible(current, margins).ok()? != outer
        || outer_for_visible(goal, margins).is_err()
        || !accepts(outer, outer, reply.system, reply.minimum, reply.maximum).ok()?
    {
        return None;
    }

    let [reported, fixed, reserved] = floors(current, goal, outer, reply)?;
    if fixed.width <= goal.width && fixed.height <= goal.height {
        return None; // 只有上限拦截时不拓展实验范围。
    }
    let [x, y, width, height] = layout.area;
    let input = ComfortInput {
        current_frame: current,
        work_area: Rect {
            x,
            y,
            width,
            height,
        },
        dpi: layout.dpi as u32,
        app_min_size: None,
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    };
    let mut projected = None;
    let mut attempt = |floor| {
        let result = evaluate_window_trial(&ComfortInput {
            app_min_size: Some(floor),
            ..input.clone()
        })
        .ok()?;
        let r = place(current, goal, result.recommended_frame)?;
        if !matches!(
            result.decision,
            DecisionKind::VisualSuggestionOnly | DecisionKind::AdjustPositionOnly
        ) || result.evidence != EvidenceSufficiency::InsufficientVisualOnly
            || !changed(current, r)
            || !within_change(current, goal, r)
            || !permits(r)
        {
            return None;
        }
        // 分别模拟丢掉本次信息、仅知道原始下限、重新施加搜索限制。
        for app_min_size in [None, Some(reported), Some(floor)] {
            let next = ComfortInput {
                current_frame: r,
                app_min_size,
                ..input.clone()
            };
            for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
                let check = evaluate(&next).ok()?;
                if check.decision != DecisionKind::KeepOriginal || check.recommended_frame != r {
                    return None;
                }
            }
        }
        if r != result.recommended_frame {
            projected.get_or_insert(r);
            return None;
        }
        Some(r)
    };
    let pinned = attempt(fixed);
    let buffered = if fixed == reserved {
        pinned
    } else {
        attempt(reserved)
    };
    Some(Comparison {
        original: None,
        pinned,
        buffered,
        projected,
    })
}

// 三组搜索下限分别为报告值、保住受阻轴、外框留足余量。未知轴的 1 只代表最小正尺寸。
fn floors(current: Rect, goal: Rect, outer: Rect, reply: &Reply) -> Option<[Size; 3]> {
    let axis = |i: usize, old: i32, new: i32, outside: i32| {
        if reply.minimum[i] == reply.system[i] {
            return Some([1, old, old]);
        }
        let hidden = i64::from(outside - old);
        let min = i64::from(reply.minimum[i]);
        if min <= hidden {
            return None;
        }
        // 物理外框先向上取整再扣掉隐藏边，现状不足一成时不允许继续缩。
        let floor =
            ((11 * min + 9) / 10 - hidden).clamp(i64::from(old.min(new)), i64::from(old)) as i32;
        Some([
            (min - hidden) as i32,
            if floor > new { old } else { floor },
            floor,
        ])
    };
    let widths = axis(0, current.width, goal.width, outer.width)?;
    let heights = axis(1, current.height, goal.height, outer.height)?;
    Some([0, 1, 2].map(|i| Size {
        width: widths[i],
        height: heights[i],
    }))
}

// 只平移到两端都允许的位置。尺寸由原算法决定，后面仍须复核四边和复算结果。
fn place(current: Rect, goal: Rect, r: Rect) -> Option<Rect> {
    let axis = |start: i32, old: i32, end: i32, target: i32, pos: i32, extent: i32| {
        if !(old.min(target)..=old.max(target)).contains(&extent) {
            return None;
        }
        let a = i64::from(start) + i64::from(old - extent);
        let b = i64::from(end) + i64::from(target - extent);
        let lo = i64::from(start.min(end)).max(a.min(b));
        let hi = i64::from(start.max(end)).min(a.max(b));
        (lo <= hi).then(|| i64::from(pos).clamp(lo, hi) as i32)
    };
    Some(Rect {
        x: axis(current.x, current.width, goal.x, goal.width, r.x, r.width)?,
        y: axis(
            current.y,
            current.height,
            goal.y,
            goal.height,
            r.y,
            r.height,
        )?,
        ..r
    })
}

mod tests {
    use super::*;
    use crate::smart_tray::rules::coords;

    const MARGINS: FrameMargins = FrameMargins {
        left: 5,
        top: 0,
        right: 7,
        bottom: 8,
    };
    const ZERO: FrameMargins = FrameMargins {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    fn sample([w, h]: [i32; 2], frame: [i32; 4], dpi: i32) -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "sample.exe".into(),
            class: "Main".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            area: [0, 0, w, h],
            frame,
            dpi,
        }
    }

    fn reply(minimum: [i32; 2]) -> Reply {
        Reply {
            system: [136, 39],
            minimum,
            maximum: [5000; 2],
        }
    }

    fn run(l: &Layout, m: FrameMargins, minimum: [i32; 2]) -> Comparison {
        compare(
            l,
            outer_for_visible(l.rect(), m).unwrap(),
            m,
            &reply(minimum),
        )
        .unwrap()
    }

    #[test]
    fn missing_width_freezes_width_and_two_solutions_prefer_it() {
        let mut l = sample([1080, 1840], [54, 92, 972, 1656], 120);
        let goal = scope::proposal(&l).unwrap();
        assert_eq!(coords(goal), [55, 167, 969, 1398]);
        let fixed = [54, 167, 972, 1398];
        let one = run(&l, MARGINS, [136, 832]);
        assert_eq!(one.original, None);
        assert_eq!(one.preferred().map(coords), Some(fixed));
        let both = run(&l, MARGINS, [892, 832]);
        assert_eq!(both.buffered.map(coords), Some([55, 167, 970, 1398]));
        assert_eq!(both.preferred().map(coords), Some(fixed));

        // 981 外框能覆盖 891 的一成余量。去掉隐藏边后，969 就不够了。
        assert_eq!(run(&l, MARGINS, [891, 832]).original, Some(goal));
        assert_eq!(
            run(&l, ZERO, [891, 832]).preferred().map(coords),
            Some(fixed)
        );
        for min in [[136, 39], [892, 39], [984, 1664]] {
            assert_eq!(run(&l, MARGINS, min).preferred(), None);
        }
        l.dpi = 144;
        assert_eq!(run(&l, MARGINS, [136, 832]).original, Some(l.rect()));
    }

    #[test]
    fn room_for_both_axes_depends_on_position_and_outer_rounding() {
        let mut l = sample([1024, 720], [77, 7, 870, 705], 96);
        let expected = |min| run(&l, MARGINS, min).preferred().map(coords);
        assert_eq!(expected([680, 356]), Some([143, 14, 737, 682]));
        assert_eq!(expected([681, 356]), Some([143, 14, 738, 682]));
        assert_eq!(expected([681, 628]), Some([142, 14, 739, 683]));
        l.frame = [0, 0, 870, 705];
        assert_eq!(run(&l, MARGINS, [681, 628]).preferred(), None);
        l.frame = [22, 12, 980, 695];
        assert!(scope::proposal(&l).is_err());
        assert!(compare(&l, l.rect(), ZERO, &reply([680, 356])).is_none());
    }

    #[test]
    fn stale_or_inconsistent_bounds_and_growth_beyond_maximum_stop() {
        let l = sample([1024, 720], [0, 0, 849, 360], 96);
        let outer = outer_for_visible(l.rect(), MARGINS).unwrap();
        let test = |r| compare(&l, outer, MARGINS, &r);
        let limit = |height| Reply {
            maximum: [861, height],
            ..reply([480, 39])
        };
        assert!(compare(&l, l.rect(), MARGINS, &limit(388)).is_none());
        assert!(test(reply([135, 39])).is_none());
        assert!(test(reply([862, 39])).is_none());
        assert!(test(limit(367)).is_none());
        assert!(test(limit(387)).is_none());
        assert_eq!(
            test(limit(388)).unwrap().original.map(coords),
            Some([47, 16, 841, 380])
        );
    }

    #[test]
    fn a_move_alone_is_rejected_when_recalculation_would_shrink_again() {
        let l = sample([2044, 820], [85, 180, 1349, 557], 192);
        // 保宽时能把上沿移到 131，但丢掉本次信息后又会缩窄 225 像素。
        let moved = Layout {
            frame: [85, 131, 1349, 557],
            ..l.clone()
        };
        assert!(within_change(
            l.rect(),
            scope::proposal(&l).unwrap(),
            moved.rect()
        ));
        assert_eq!(
            crate::smart_tray::rules::suggest(&moved).map(coords),
            Ok([460, 99, 1124, 557])
        );
        assert_eq!(run(&l, MARGINS, [136, 320]).preferred(), None);
    }

    #[test]
    fn one_pixel_can_cross_the_edge_guard_even_when_the_answer_is_stable() {
        let mut l = sample([1920, 1040], [0, 0, 1632, 936], 96);
        let min = [1333, 472];
        let first = run(&l, MARGINS, min);
        assert_eq!(first.original, None);
        assert_eq!(first.preferred().map(coords), Some([232, 39, 1455, 936]));
        l.frame[3] += 1;
        let goal = scope::proposal(&l).unwrap();
        assert_eq!(coords(goal), [233, 39, 1453, 937]);
        // 右边将到 1687，超过原建议 1686。守住四边界限会重新跳过。
        let second = run(&l, MARGINS, min);
        assert_eq!(second.preferred(), None);
        assert_eq!(
            second.with_projection().map(coords),
            Some([231, 39, 1455, 937])
        );
        l.frame = [0, 0, 1631, 936];
        assert_eq!(run(&l, MARGINS, min).with_projection(), Some(l.rect()));
    }

    #[test]
    fn withholding_the_width_candidate_moves_the_jump_to_the_height_report() {
        let l = sample([2560, 1400], [0, 0, 2176, 1372], 144);
        assert_eq!(run(&l, MARGINS, [136, 39]).with_projection(), None);
        // 宽下限刚超过预填和明显超过预填时，都只有同一个保高解。
        for width in [137, 138, 1094] {
            let one = run(&l, MARGINS, [width, 39]);
            assert_eq!(one.preferred(), None);
            assert_eq!(one.projected.map(coords), Some([358, 0, 1843, 1372]));
        }
        // 若此前一直保持原框，高下限只多报一个像素，原建议就会让宽度突减 333。
        let both = run(&l, MARGINS, [1094, 40]);
        assert_eq!(both.original.map(coords), Some([358, 28, 1843, 1326]));
    }

    #[test]
    fn projected_placement_never_replaces_a_valid_answer_or_shrinks_an_unknown_axis() {
        let l = sample([1080, 1840], [54, 92, 973, 1656], 120);
        let one = run(&l, MARGINS, [136, 832]);
        assert_eq!(one.preferred(), None);
        assert_eq!(
            one.with_projection().map(coords),
            Some([54, 167, 973, 1398])
        );
        let both = run(&l, MARGINS, [892, 832]);
        assert_eq!(both.with_projection(), both.preferred());
        assert_eq!(both.preferred().map(coords), Some([55, 167, 970, 1398]));
        assert_eq!(run(&l, MARGINS, [136, 39]).with_projection(), None);
    }
}
