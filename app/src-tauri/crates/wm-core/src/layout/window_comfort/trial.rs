//! 主动试调时可选的少改宽高策略。自动开窗与添加应用仍然使用原建议。
use super::{
    candidates::validate_and_prepare,
    evaluate_window_comfort, frame_inside_work_area,
    scoring::{full_visual_score, ideal_position, visual_scores},
    ComfortError, ComfortInput, ComfortResult, DecisionKind, Rect, Size,
};
use crate::window_write::{classify_readback, ReadbackVerdict};

/// 用于主动试调和只读对照。只细化起点在工作区内、符合应用下限的改尺寸建议。
pub fn evaluate_window_trial(input: &ComfortInput) -> Result<ComfortResult, ComfortError> {
    let plan = validate_and_prepare(input)?;
    Ok(super::scoring::evaluate_prepared(input, plan, true))
}

// 从已通过检查的一端向另一端收窄。即使取整使得分波动，返回的点也已通过检查。
pub(super) fn approach(start: i32, end: i32, accepts: impl Fn(i32) -> bool) -> i32 {
    let at = |step| start + (end - start).signum() * step;
    let (mut low, mut high) = (0, (end - start).abs());
    while low < high {
        let mid = low + (high - low + 1) / 2;
        if accepts(at(mid)) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    at(low)
}

pub(super) fn closer_frame(input: &ComfortInput, goal: Rect) -> Option<Rect> {
    let current = input.current_frame;
    let area = input.work_area;
    if !frame_inside_work_area(current, area)
        || input
            .app_min_size
            .is_some_and(|min| !min.fits(Size::of(current)))
    {
        return None;
    }
    // 优先保留已有的少改结果。只有没找到稳定方案才单独尝试保宽。
    if let Some(frame) = full_score_frame(input, goal) {
        return Some(frame);
    }
    if current.width <= goal.width {
        return None;
    }
    let size = Size::of(goal);
    let bias = input.preference.density_bias;
    let scores = |s| visual_scores(s, Size::of(area), input.dpi, bias);
    let floor = scores(size);
    let at = |width| {
        let x = ideal_position(Size { width, ..size }, area, input.preference).x;
        Rect { x, width, ..goal }
    };
    // 起点合规且原建议改了尺寸，因此原建议已居中。居中放宽时，左边只向左、右边只向右。
    let left = goal.x.min(current.x);
    let right = (goal.x + goal.width).max(current.x + current.width);
    let width = approach(goal.width, current.width, |w| {
        let frame = at(w);
        frame.x >= left
            && frame.x + w <= right
            && scores(Size::of(frame))
                .into_iter()
                .zip(floor)
                .all(|(s, min)| s >= min)
    });
    let frame = at(width);
    if width == goal.width
        || Size::of(frame) == Size::of(current)
        || classify_readback(current, frame) == ReadbackVerdict::WithinTolerance
    {
        return None;
    }
    stable_frame(input, frame)
}

fn full_score_frame(input: &ComfortInput, goal: Rect) -> Option<Rect> {
    if !full_visual_score(Size::of(goal), input) {
        return None;
    }
    let frame = closer_full_frame(input, input.current_frame, goal);
    if Size::of(frame) == Size::of(goal) || Size::of(frame) == Size::of(input.current_frame) {
        return None;
    }
    stable_frame(input, frame)
}

// 先尽量保住原高度，再少改宽度。两端尺寸都合法，每步都必须保住各项满分。
pub(super) fn closer_full_frame(input: &ComfortInput, current: Rect, goal: Rect) -> Rect {
    let mut size = Size::of(goal);
    size.height = approach(size.height, current.height, |height| {
        full_visual_score(Size { height, ..size }, input)
    });
    size.width = approach(size.width, current.width, |width| {
        full_visual_score(Size { width, ..size }, input)
    });
    // 不越过旧建议，也不向相反方向挪。
    let mut frame = ideal_position(size, input.work_area, input.preference);
    let between = |v: i32, a: i32, b: i32| v.clamp(a.min(b), a.max(b));
    frame.x = between(frame.x, current.x, goal.x);
    frame.y = between(frame.y, current.y, goal.y);
    frame
}

fn stable_frame(input: &ComfortInput, frame: Rect) -> Option<Rect> {
    if !frame_inside_work_area(frame, input.work_area) {
        return None;
    }
    let again = evaluate_window_comfort(&ComfortInput {
        current_frame: frame,
        ..input.clone()
    })
    .ok()?;
    (again.decision == DecisionKind::KeepOriginal && again.recommended_frame == frame)
        .then_some(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::window_comfort::{
        work_area_margins, DisplayConstraints, EvidenceSufficiency, VerifiedDisplayConstraints,
    };

    fn sample([width, height]: [i32; 2], [x, y, w, h]: [i32; 4], dpi: u32) -> ComfortInput {
        ComfortInput {
            work_area: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            current_frame: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            dpi,
            app_min_size: None,
            display_constraints: DisplayConstraints::Unknown,
            preference: Default::default(),
        }
    }

    fn edges(r: Rect) -> [i32; 6] {
        [r.x, r.y, r.x + r.width, r.y + r.height, r.width, r.height]
    }

    #[test]
    fn nearby_sizes_do_not_jump_to_a_large_window() {
        let floor = Size {
            width: 896,
            height: 570,
        };
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for (centered, y, min) in [
                (true, 178, None),
                (false, 178, None),
                (true, 235, Some(floor)),
            ] {
                let mut previous = None;
                for width in 832..=960 {
                    let x = if centered { (1920 - width) / 2 } else { 512 };
                    let mut input = sample([1920, 1040], [x, y, width, 570], 96);
                    input.app_min_size = min;
                    let frame = evaluate(&input).unwrap().recommended_frame;
                    if let Some(min) = min {
                        assert!(min.fits(Size::of(frame)));
                    }
                    if let Some(last) = previous {
                        assert!(
                            edges(last)
                                .into_iter()
                                .zip(edges(frame))
                                .all(|(a, b)| a.abs_diff(b) <= 4),
                            "{width}: {last:?} -> {frame:?}"
                        );
                    }
                    previous = Some(frame);
                    if width == 896 || width == 897 {
                        assert_eq!(
                            classify_readback(input.current_frame, frame),
                            ReadbackVerdict::WithinTolerance,
                            "{width}: {frame:?}"
                        );
                    }
                    input.current_frame = frame;
                    assert_eq!(
                        evaluate(&input).unwrap().decision,
                        DecisionKind::KeepOriginal
                    );
                }
            }
        }
    }

    #[test]
    fn wide_windows_cross_the_keep_boundary_without_a_large_resize() {
        for dpi in [96, 120, 144, 192] {
            let px = |dip| dip * dpi as i32 / 96;
            for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
                let mut previous = None;
                // 扫过保持边界和两组满分参考换档的位置，避免把跳变推给下一个宽度。
                for width in px(1191)..=px(1392) {
                    let mut input = sample(
                        [px(1920), px(1040)],
                        [px(314), px(235), width, px(570)],
                        dpi,
                    );
                    let frame = evaluate(&input).unwrap().recommended_frame;
                    // 这一段有足够高度可用，补高时不必牺牲已有宽度。
                    assert!(frame.width >= width, "{dpi} DPI, {width}: {frame:?}");
                    if dpi == 96 && matches!(width, 1291 | 1292) {
                        assert_eq!(
                            classify_readback(input.current_frame, frame),
                            ReadbackVerdict::WithinTolerance
                        );
                    }
                    if let Some(last) = previous {
                        assert!(
                            edges(last)
                                .into_iter()
                                .zip(edges(frame))
                                .all(|(a, b)| a.abs_diff(b) <= px(32) as u32),
                            "{dpi} DPI, {width}: {last:?} -> {frame:?}"
                        );
                    }
                    previous = Some(frame);
                    input.current_frame = frame;
                    assert_eq!(
                        evaluate(&input).unwrap().decision,
                        DecisionKind::KeepOriginal
                    );
                }
            }
        }
    }

    #[test]
    fn narrow_windows_keep_reading_room_on_an_ultrawide_screen() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for (x, y) in [(389, 122), (0, -456)] {
                let mut previous = None;
                // 扫过原来 504 到 505 的跳变和有效宽度进入平台的位置。
                for width in 320..=1080 {
                    let mut input = sample([5120, 1368], [x, y, width, 725], 144);
                    input.work_area.y = -456;
                    let frame = evaluate(&input).unwrap().recommended_frame;
                    assert!(
                        frame.width >= width.max(780) && frame.height >= 725,
                        "{width}: {frame:?}"
                    );
                    if let Some(last) = previous {
                        assert!(
                            edges(last)
                                .into_iter()
                                .zip(edges(frame))
                                .all(|(a, b)| a.abs_diff(b) <= 36),
                            "{width}: {last:?} -> {frame:?}"
                        );
                    }
                    previous = Some(frame);
                    input.current_frame = frame;
                    assert_eq!(
                        evaluate(&input).unwrap().decision,
                        DecisionKind::KeepOriginal
                    );
                }
            }
        }
    }

    #[test]
    fn widening_a_narrow_window_does_not_change_course_at_the_corner() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            let mut previous = None;
            // 120 DPI 下，20 是贴边界线。继续扫过放大后可能再次贴边的位置。
            for x in 0..=64 {
                let mut input = sample([7680, 1800], [x, 20, 571, 307], 120);
                input.app_min_size = Some(Size {
                    width: 15,
                    height: 89,
                });
                let goal = evaluate(&input).unwrap().recommended_frame;
                assert_eq!((goal.width, goal.height), (1056, 641));
                if let Some(last) = previous {
                    assert!(
                        edges(last)
                            .into_iter()
                            .zip(edges(goal))
                            .all(|(a, b)| a.abs_diff(b) <= 2),
                        "{x}: {last:?} -> {goal:?}"
                    );
                }
                previous = Some(goal);
                input.current_frame = goal;
                assert_eq!(
                    evaluate(&input).unwrap().decision,
                    DecisionKind::KeepOriginal
                );
            }
        }
    }

    #[test]
    fn widening_near_a_corner_can_cross_the_edge_without_a_second_move() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for min in [
                None,
                Some(Size {
                    width: 15,
                    height: 89,
                }),
            ] {
                for x in [21, 20, 22, 23, 2000] {
                    let mut previous = None;
                    // 宽 595 和 596 曾分别落到纵向平衡区和贴边区，纵坐标相差 336。
                    for width in 540..=660 {
                        let mut input = sample([7680, 1800], [x, 20, width, 307], 120);
                        input.app_min_size = min;
                        let goal = evaluate(&input).unwrap().recommended_frame;
                        assert!(goal.width >= width.max(650) && goal.height >= 307);
                        if let Some(last) = previous {
                            assert!(
                                edges(last)
                                    .into_iter()
                                    .zip(edges(goal))
                                    .all(|(a, b)| a.abs_diff(b) <= 48),
                                "x={x}, width={width}: {last:?} -> {goal:?}"
                            );
                        }
                        previous = Some(goal);
                        input.current_frame = goal;
                        assert_eq!(
                            evaluate(&input).unwrap().decision,
                            DecisionKind::KeepOriginal
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_window_edge_and_movement_tolerances_do_not_stack() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for (area, dpi, start, axis) in [
                ([5120, 1392], 240, [3802, 633, 1277, 719], 0),
                ([5120, 1392], 240, [3802, 672, 1277, 683], 3),
                ([5120, 1440], 120, [21, 20, 646, 326], 0),
                ([7680, 2140], 192, [32, 32, 838, 1783], 0),
                ([7680, 2140], 192, [6701, 1613, 921, 526], 2),
                ([6400, 1600], 240, [5241, 267, 1158, 1332], 0),
                ([6400, 1600], 240, [5241, 267, 1158, 1332], 1),
                ([6400, 1600], 240, [5241, 267, 1158, 1332], 2),
                ([6400, 1600], 240, [5241, 267, 1158, 1332], 3),
            ] {
                let mut next = start;
                next[axis] += 1;
                let [a, b] = [start, next].map(|r| {
                    let mut input = sample(area, r, dpi);
                    input.current_frame = evaluate(&input).unwrap().recommended_frame;
                    let again = evaluate(&input).unwrap();
                    assert_eq!(again.decision, DecisionKind::KeepOriginal);
                    edges(input.current_frame)
                });
                let close = a.into_iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 48);
                assert!(close, "{start:?} axis={axis}: {a:?} -> {b:?}");
            }
        }
    }

    #[test]
    fn nearby_sizes_preserve_an_edge_or_a_single_axis_move() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for (x, y) in [(1000, 465), (0, 0), (60, 440), (1007, 420)] {
                let mut previous = None;
                for width in 796..=996.min(1920 - x) {
                    let mut input = sample([1920, 1040], [x, y, width, 570], 96);
                    let frame = evaluate(&input).unwrap().recommended_frame;
                    if let Some(last) = previous {
                        let limit = if width == 897 { 4 } else { 24 };
                        assert!(
                            edges(last)
                                .into_iter()
                                .zip(edges(frame))
                                .all(|(a, b)| a.abs_diff(b) <= limit),
                            "{x},{y} at {width}: {last:?} -> {frame:?}"
                        );
                    }
                    previous = Some(frame);
                    input.current_frame = frame;
                    assert_eq!(
                        evaluate(&input).unwrap().decision,
                        DecisionKind::KeepOriginal
                    );
                }
            }
        }
    }

    #[test]
    fn one_pixel_near_an_edge_does_not_switch_the_axis_of_a_large_move() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            for (a, b) in [
                ([1006, 420, 895, 570], [1007, 420, 895, 570]),
                ([1007, 420, 895, 570], [1007, 420, 895, 571]),
                ([1000, 465, 878, 566], [1000, 465, 878, 567]),
            ] {
                let [first, next] = [a, b].map(|r| {
                    let mut input = sample([1920, 1040], r, 96);
                    input.current_frame = evaluate(&input).unwrap().recommended_frame;
                    assert_eq!(
                        evaluate(&input).unwrap().decision,
                        DecisionKind::KeepOriginal
                    );
                    input.current_frame
                });
                assert!(
                    edges(first)
                        .into_iter()
                        .zip(edges(next))
                        .all(|(x, y)| x.abs_diff(y) <= 8),
                    "{a:?} -> {b:?}: {first:?} -> {next:?}"
                );
            }
        }
    }

    #[test]
    fn growing_less_does_not_move_farther() {
        let input = sample([1410, 1410], [20, 66, 535, 172], 120);
        let base = evaluate_window_comfort(&input).unwrap().recommended_frame;
        let trial = evaluate_window_trial(&input).unwrap().recommended_frame;
        assert!(trial.height < base.height);
        assert!((20..=base.x).contains(&trial.x));
        assert!((66..=base.y).contains(&trial.y));
    }

    #[test]
    fn small_windows_reach_the_roomier_reference_in_normal_mode() {
        // 150% 的模拟相册需要比 618 个逻辑像素更高的窗口才能显示第二排名称。
        for (area, start, dpi, expected) in [
            ([1920, 1040], [780, 292, 360, 270], 96, [1228, 790]),
            ([1536, 960], [568, 250, 400, 300], 120, [983, 729]),
            ([2560, 1400], [1010, 378, 540, 405], 144, [1638, 1064]),
        ] {
            let mut input = sample(area, start, dpi);
            let frame = evaluate_window_comfort(&input).unwrap().recommended_frame;
            let trial = evaluate_window_trial(&input).unwrap().recommended_frame;
            assert_eq!([frame.width, frame.height], expected);
            assert!(trial.height < frame.height);
            assert!(frame_inside_work_area(frame, input.work_area));
            input.current_frame = frame;
            assert_eq!(
                evaluate_window_comfort(&input).unwrap().decision,
                DecisionKind::KeepOriginal
            );
        }
    }

    #[test]
    fn small_window_growth_eases_back_before_the_keep_range() {
        // 从左上角扫过整段过渡，检查四边，避免尺寸连续但位置跳变。
        let mut previous = None;
        for width in 500..=800 {
            let mut input = sample([1600, 1000], [0, 0, width, 500], 96);
            let frame = evaluate_window_comfort(&input).unwrap().recommended_frame;
            if let Some(last) = previous {
                assert!(
                    edges(last)
                        .into_iter()
                        .zip(edges(frame))
                        .all(|(a, b)| a.abs_diff(b) <= 8),
                    "{width}: {last:?} -> {frame:?}"
                );
            }
            previous = Some(frame);
            input.current_frame = frame;
            assert_eq!(
                evaluate_window_comfort(&input).unwrap().decision,
                DecisionKind::KeepOriginal
            );
        }
    }

    #[test]
    fn growth_keeps_small_windows_useful_and_stops_after_rounding() {
        for evaluate in [evaluate_window_comfort, evaluate_window_trial] {
            let small = sample([1920, 1040], [300, 200, 360, 280], 96);
            let frame = evaluate(&small).unwrap().recommended_frame;
            assert!(frame.width >= 720 && frame.height >= 560);
            assert!(frame_inside_work_area(frame, small.work_area));

            // 直接把走到保持区的距离翻倍会给出 680 × 347，比例取整后仍要再动一次。
            let mut input = sample([1280, 676], [532, 1, 678, 346], 96);
            input.current_frame = evaluate(&input).unwrap().recommended_frame;
            assert_eq!(
                evaluate(&input).unwrap().decision,
                DecisionKind::KeepOriginal
            );
        }
    }

    #[test]
    fn trial_clips_movement_and_stays_visual_on_scaled_screen() {
        // 若直接采用新锚点，y 会从 115 变为 373，超过原建议的 142。
        let mut input = sample([2080, 2080], [382, 115, 1497, 760], 192);
        let base = evaluate_window_comfort(&input).unwrap();
        let result = evaluate_window_trial(&input).unwrap();
        let goal = result.recommended_frame;
        assert_eq!(
            base.recommended_frame,
            Rect {
                height: 1705,
                ..goal
            }
        );
        assert_eq!(
            goal,
            Rect {
                x: 291,
                y: 142,
                width: 1497,
                height: 1096
            }
        );
        assert_eq!(result.decision, DecisionKind::VisualSuggestionOnly);
        assert_eq!(result.evidence, EvidenceSufficiency::InsufficientVisualOnly);
        assert!(result.usable_options.is_empty());
        assert_eq!(
            result.recommended_margins,
            work_area_margins(goal, input.work_area)
        );
        assert!(full_visual_score(Size::of(goal), &input));
        input.current_frame = goal;
        let again = evaluate_window_trial(&input).unwrap();
        assert_eq!(again.decision, DecisionKind::KeepOriginal);
        assert_eq!(again.recommended_frame, goal);
    }

    #[test]
    fn preserve_width_stops_at_the_edge_or_first_weaker_score() {
        // 全留原宽会在 1233 时多挪左边一像素。只保留能通过检查的部分，避免退回 690。
        for (mut input, left, width) in [
            (sample([1256, 2292], [12, 52, 1232, 1925], 144), 12, 1232),
            (sample([1256, 2292], [12, 52, 1233, 1925], 144), 12, 1232),
            // 1524 会降低有效宽度分，即使总分仍有改善也不换。
            (sample([2160, 3792], [108, 284, 1944, 3223], 96), 318, 1523),
        ] {
            let base = evaluate_window_comfort(&input).unwrap().recommended_frame;
            let trial = evaluate_window_trial(&input).unwrap();
            let expected = Rect {
                x: left,
                width,
                ..base
            };
            assert_eq!(trial.recommended_frame, expected);
            assert_eq!(trial.evidence, EvidenceSufficiency::InsufficientVisualOnly);
            input.current_frame = expected;
            assert_eq!(
                evaluate_window_trial(&input).unwrap().decision,
                DecisionKind::KeepOriginal
            );
        }
    }

    #[test]
    fn trial_preserves_other_cases_and_falls_back_if_projected_frame_would_move() {
        let same = |t: &ComfortInput| {
            let old = evaluate_window_comfort(t).unwrap();
            assert_eq!(evaluate_window_trial(t).unwrap(), old);
        };
        // #401 常规样本 2969。夹到 (259, 73) 的 613 × 748 会在下一次试调时再挪一次。
        same(&sample([1440, 840], [7, 73, 430, 748], 96));
        // 原建议需要加宽，分项未满时即使总分相同也照旧。
        same(&sample([1080, 1872], [280, 343, 510, 819], 120));
        let mut t = sample([1920, 1040], [747, 28, 525, 878], 96);
        assert_ne!(evaluate_window_trial(&t), evaluate_window_comfort(&t));
        t.preference.prefer_centered_transient = true;
        same(&t);
        t.preference = Default::default();
        let min = Size {
            width: 640,
            height: 480,
        };
        t.app_min_size = Some(min);
        same(&t);
        t.display_constraints = DisplayConstraints::Verified(VerifiedDisplayConstraints {
            min_usable: min,
            max_useful: None,
            preferred_band: None,
            coupled_options: Vec::new(),
        });
        same(&t);
    }
}
