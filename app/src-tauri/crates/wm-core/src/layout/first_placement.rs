//! 001-A 首次摆放纯空间预计算与候选选择（#352 / ADR 0020）。
//!
//! 仅处理同一显示器工作区内“已有 1 个普通窗口 + 新出现 1 个普通窗口”的零搜索开销方案：
//! 以预计算锚点生成有限候选集，并要求候选对新旧双方的局部遮挡都严格缩减且达到最小可读增益。

use crate::auto_fit_policy::DisplayState;
use crate::frame_geometry::{validate, Rect};

/// 新暴露条带的最小厚度（物理像素）：排除 1..71px 的微移，避免只挪动几像素的伪改善。
pub const MIN_EXPOSED_STRIP_PX: i32 = 72;

/// 部分重叠场景下至少需释放原重叠面积的百分比，排除几乎无视觉收益的微小挪动。
pub const MIN_FREED_OVERLAP_PCT: i64 = 15;

/// 释放面积至少需占较小数窗口面积的百分比，确保双方都能多看到有意义的内容区域。
pub const MIN_WINDOW_AREA_SHARE_PCT: i64 = 8;

/// 收益接近容差（占原重叠面积的百分比）：在此范围内优先选择移动距离更短的候选。
pub const SIMILAR_GAIN_TOLERANCE_PCT: i64 = 5;

/// 已有窗口快照（坐标为显示器工作区同单位物理像素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExistingWindowSnapshot {
    pub id: u64,
    pub frame: Rect,
    pub display_state: DisplayState,
}

/// 预计算跳过原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareSkipReason {
    InvalidWorkArea,
    NoExistingWindow,
    MultipleExistingWindows,
    ExistingNotNormal,
    ExistingOutsideWorkArea,
}

/// 单显示器首次摆放预计算结果（锚点顺序为 `[work_start, existing_start, existing_end, work_end]`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedMonitorPlacement {
    pub work_area: Rect,
    pub existing_id: u64,
    pub existing_frame: Rect,
    pub free_left: i32,
    pub free_right: i32,
    pub free_top: i32,
    pub free_bottom: i32,
    pub x_anchors: [i32; 4],
    pub y_anchors: [i32; 4],
}

/// 首次摆放纯空间决策结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstPlacementDecision {
    AlreadyFits,
    MoveTo(Rect),
    NoMeaningfulGain,
    NoSafePlacement,
    InvalidInput,
}

fn right_i64(r: Rect) -> i64 {
    i64::from(r.x) + i64::from(r.width)
}

fn bottom_i64(r: Rect) -> i64 {
    i64::from(r.y) + i64::from(r.height)
}

fn area_i64(r: Rect) -> i64 {
    i64::from(r.width) * i64::from(r.height)
}

fn contains(outer: Rect, inner: Rect) -> bool {
    i64::from(inner.x) >= i64::from(outer.x)
        && i64::from(inner.y) >= i64::from(outer.y)
        && right_i64(inner) <= right_i64(outer)
        && bottom_i64(inner) <= bottom_i64(outer)
}

/// 计算两矩形的正面积交集；无交集、仅贴边或输入非法时返回 `None`。
pub fn rect_intersection(a: Rect, b: Rect) -> Option<Rect> {
    if validate(a).is_err() || validate(b).is_err() {
        return None;
    }
    let left = i64::from(a.x).max(i64::from(b.x));
    let top = i64::from(a.y).max(i64::from(b.y));
    let right = right_i64(a).min(right_i64(b));
    let bottom = bottom_i64(a).min(bottom_i64(b));
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        x: i32::try_from(left).ok()?,
        y: i32::try_from(top).ok()?,
        width: i32::try_from(right - left).ok()?,
        height: i32::try_from(bottom - top).ok()?,
    })
}

fn to_local(overlap: Rect, origin: Rect) -> Option<Rect> {
    Some(Rect {
        x: i32::try_from(i64::from(overlap.x) - i64::from(origin.x)).ok()?,
        y: i32::try_from(i64::from(overlap.y) - i64::from(origin.y)).ok()?,
        width: overlap.width,
        height: overlap.height,
    })
}

fn is_strict_subset(old_local: Rect, new_local: Option<Rect>) -> bool {
    match new_local {
        None => true,
        Some(new_rect) => contains(old_local, new_rect) && new_rect != old_local,
    }
}

/// 预计算单显示器上已有单窗口的空闲边距与候选锚点。
pub fn prepare_monitor_placement(
    work_area: Rect,
    existing_windows: &[ExistingWindowSnapshot],
) -> Result<PreparedMonitorPlacement, PrepareSkipReason> {
    if validate(work_area).is_err() {
        return Err(PrepareSkipReason::InvalidWorkArea);
    }
    let existing = match existing_windows {
        [] => return Err(PrepareSkipReason::NoExistingWindow),
        [single] => *single,
        [_, _, ..] => return Err(PrepareSkipReason::MultipleExistingWindows),
    };
    if existing.display_state != DisplayState::Normal {
        return Err(PrepareSkipReason::ExistingNotNormal);
    }
    if validate(existing.frame).is_err() || !contains(work_area, existing.frame) {
        return Err(PrepareSkipReason::ExistingOutsideWorkArea);
    }
    let (w, e) = (work_area, existing.frame);
    let wr = i32::try_from(right_i64(w)).map_err(|_| PrepareSkipReason::InvalidWorkArea)?;
    let wb = i32::try_from(bottom_i64(w)).map_err(|_| PrepareSkipReason::InvalidWorkArea)?;
    let er = i32::try_from(right_i64(e)).map_err(|_| PrepareSkipReason::ExistingOutsideWorkArea)?;
    let eb =
        i32::try_from(bottom_i64(e)).map_err(|_| PrepareSkipReason::ExistingOutsideWorkArea)?;
    Ok(PreparedMonitorPlacement {
        work_area: w,
        existing_id: existing.id,
        existing_frame: e,
        // contains 已确保各边距非负且不超出 i32。
        free_left: (i64::from(e.x) - i64::from(w.x)) as i32,
        free_right: (i64::from(wr) - i64::from(er)) as i32,
        free_top: (i64::from(e.y) - i64::from(w.y)) as i32,
        free_bottom: (i64::from(wb) - i64::from(eb)) as i32,
        x_anchors: [w.x, e.x, er, wr],
        y_anchors: [w.y, e.y, eb, wb],
    })
}

/// 判定候选位置是否保持新窗尺寸不变、完全落在工作区内，且对新旧双方的局部遮挡都严格缩减。
pub fn is_strict_bidirectional_improvement(
    work_area: Rect,
    existing: Rect,
    incoming: Rect,
    candidate: Rect,
) -> bool {
    if [work_area, existing, incoming, candidate]
        .iter()
        .any(|r| validate(*r).is_err())
        || !contains(work_area, existing)
        || !contains(work_area, incoming)
        || !contains(work_area, candidate)
        || candidate.width != incoming.width
        || candidate.height != incoming.height
    {
        return false;
    }
    let Some(old_ov) = rect_intersection(existing, incoming) else {
        return false;
    };
    let (Some(old_ex), Some(old_in)) = (to_local(old_ov, existing), to_local(old_ov, incoming))
    else {
        return false;
    };
    let (new_ex, new_in) = match rect_intersection(existing, candidate) {
        None => (None, None),
        Some(ov) => match (to_local(ov, existing), to_local(ov, candidate)) {
            (Some(a), Some(b)) => (Some(a), Some(b)),
            _ => return false,
        },
    };
    is_strict_subset(old_ex, new_ex) && is_strict_subset(old_in, new_in)
}

#[derive(Clone, Copy)]
struct EvaluatedCandidate {
    rect: Rect,
    separated: bool,
    freed_area: i64,
    dist_sq: u128,
    abs_dy: u64,
    abs_dx: u64,
}

fn candidate_key(c: &EvaluatedCandidate) -> (u128, bool, u64, u64, i32, i32) {
    (
        c.dist_sq,
        !c.separated,
        c.abs_dy,
        c.abs_dx,
        c.rect.y,
        c.rect.x,
    )
}

fn push_unique(out: &mut Vec<Rect>, x: i64, y: i64, incoming: Rect) {
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return;
    };
    let rect = Rect {
        x,
        y,
        width: incoming.width,
        height: incoming.height,
    };
    if !out.contains(&rect) {
        out.push(rect);
    }
}

fn build_candidates(p: &PreparedMonitorPlacement, incoming: Rect) -> Vec<Rect> {
    let [wl, el, er, wr] = p.x_anchors.map(i64::from);
    let [wt, et, eb, wb] = p.y_anchors.map(i64::from);
    let (iw, ih) = (i64::from(incoming.width), i64::from(incoming.height));
    let (ix, iy) = (i64::from(incoming.x), i64::from(incoming.y));
    let mut out = Vec::with_capacity(16);
    for x in [er, el - iw, wr - iw, wl] {
        push_unique(&mut out, x, iy, incoming);
    }
    for y in [eb, et - ih, wb - ih, wt] {
        push_unique(&mut out, ix, y, incoming);
    }
    for x in [er, el - iw] {
        for y in [eb, et - ih] {
            push_unique(&mut out, x, y, incoming);
        }
    }
    for x in [wl, wr - iw] {
        for y in [wt, wb - ih] {
            push_unique(&mut out, x, y, incoming);
        }
    }
    out
}

/// 仅从预计算锚点生成的 O(1) 有限候选集中选择新窗口首次摆放目标。
pub fn select_first_placement(
    prepared: &PreparedMonitorPlacement,
    incoming: Rect,
) -> FirstPlacementDecision {
    let (work, existing) = (prepared.work_area, prepared.existing_frame);
    if validate(work).is_err()
        || validate(existing).is_err()
        || validate(incoming).is_err()
        || !contains(work, existing)
        || !contains(work, incoming)
    {
        return FirstPlacementDecision::InvalidInput;
    }
    let Some(old_ov) = rect_intersection(existing, incoming) else {
        return FirstPlacementDecision::AlreadyFits;
    };

    let (old_area, min_win_area) = (area_i64(old_ov), area_i64(existing).min(area_i64(incoming)));
    let (in_x, in_y) = (i64::from(incoming.x), i64::from(incoming.y));
    let (mut saw_strict, mut passing) = (false, Vec::new());

    for cand in build_candidates(prepared, incoming) {
        if !is_strict_bidirectional_improvement(work, existing, incoming, cand) {
            continue;
        }
        saw_strict = true;
        let new_ov = rect_intersection(existing, cand);
        let freed_area = old_area - new_ov.map_or(0, area_i64);
        let exposed_span = match new_ov {
            None => old_ov.width.min(old_ov.height),
            Some(ov) => (old_ov.width - ov.width).max(old_ov.height - ov.height),
        };
        let abs_dx = i64::from(cand.x).abs_diff(in_x);
        let abs_dy = i64::from(cand.y).abs_diff(in_y);
        let move_dist = abs_dx.saturating_add(abs_dy);

        // 排除仅露出一小条的微移；部分错开时额外要求释放比例与移动性价比达标。
        let basic_gain = exposed_span >= MIN_EXPOSED_STRIP_PX
            && i128::from(freed_area) * 100
                >= i128::from(min_win_area) * i128::from(MIN_WINDOW_AREA_SHARE_PCT);
        let partial_ok = new_ov.is_none()
            || (i128::from(freed_area) * 100
                >= i128::from(old_area) * i128::from(MIN_FREED_OVERLAP_PCT)
                && u128::from(exposed_span as u32) * 2 >= u128::from(move_dist));
        if !basic_gain || !partial_ok {
            continue;
        }
        passing.push(EvaluatedCandidate {
            rect: cand,
            separated: new_ov.is_none(),
            freed_area,
            dist_sq: u128::from(abs_dx) * u128::from(abs_dx)
                + u128::from(abs_dy) * u128::from(abs_dy),
            abs_dy,
            abs_dx,
        });
    }

    if !saw_strict {
        return FirstPlacementDecision::NoSafePlacement;
    }
    if passing.is_empty() {
        return FirstPlacementDecision::NoMeaningfulGain;
    }
    // 统一在全部达标候选中按收益容差筛选：仅在收益接近时优先最短位移，位移相同再偏好完全分离。
    let best_freed = passing.iter().map(|c| c.freed_area).max().unwrap_or(0);
    let tolerance = (i128::from(old_area) * i128::from(SIMILAR_GAIN_TOLERANCE_PCT)) / 100;
    let best = passing
        .iter()
        .filter(|c| i128::from(best_freed - c.freed_area) <= tolerance)
        .min_by_key(|c| candidate_key(c))
        .expect("best_freed candidate satisfies tolerance");
    FirstPlacementDecision::MoveTo(best.rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn snap(id: u64, frame: Rect, state: DisplayState) -> ExistingWindowSnapshot {
        ExistingWindowSnapshot {
            id,
            frame,
            display_state: state,
        }
    }

    #[test]
    fn a3_feasibility_sample_and_mirrors_are_strict_bidirectional() {
        let (work, ex, inc) = (
            r(0, 0, 1440, 900),
            r(80, 160, 880, 680),
            r(380, 166, 640, 660),
        );
        assert!(is_strict_bidirectional_improvement(
            work,
            ex,
            inc,
            r(740, 166, 640, 660)
        ));
        let prep = prepare_monitor_placement(work, &[snap(1, ex, DisplayState::Normal)]).unwrap();
        let FirstPlacementDecision::MoveTo(target) = select_first_placement(&prep, inc) else {
            panic!("expected MoveTo");
        };
        assert_eq!((target.width, target.height), (640, 660));
        assert!(
            contains(work, target) && is_strict_bidirectional_improvement(work, ex, inc, target)
        );

        // 水平镜像：已有窗口靠右，新窗应向左让出空间。
        let (ex_h, inc_h) = (r(480, 160, 880, 680), r(420, 166, 640, 660));
        let prep_h =
            prepare_monitor_placement(work, &[snap(1, ex_h, DisplayState::Normal)]).unwrap();
        let FirstPlacementDecision::MoveTo(t_h) = select_first_placement(&prep_h, inc_h) else {
            panic!("expected mirrored horizontal MoveTo");
        };
        assert!(is_strict_bidirectional_improvement(work, ex_h, inc_h, t_h));

        // 垂直镜像：转置宽高与坐标。
        let (w_v, ex_v, inc_v) = (
            r(0, 0, 900, 1440),
            r(160, 80, 680, 880),
            r(166, 380, 660, 640),
        );
        let prep_v =
            prepare_monitor_placement(w_v, &[snap(1, ex_v, DisplayState::Normal)]).unwrap();
        let FirstPlacementDecision::MoveTo(t_v) = select_first_placement(&prep_v, inc_v) else {
            panic!("expected vertical MoveTo");
        };
        assert!(is_strict_bidirectional_improvement(w_v, ex_v, inc_v, t_v));
    }

    #[test]
    fn a3_rejects_new_occlusion_on_either_side_and_out_of_work_area() {
        let (work, ex, inc) = (
            r(0, 0, 1440, 900),
            r(80, 160, 880, 680),
            r(380, 166, 640, 660),
        );
        // (740, 124) 虽减少总重叠面积，但在 existing 顶部新遮挡 6px。
        assert!(!is_strict_bidirectional_improvement(
            work,
            ex,
            inc,
            r(740, 124, 640, 660)
        ));
        // 反向新遮挡：下移使 incoming 自身新覆盖原本未遮挡区域。
        assert!(!is_strict_bidirectional_improvement(
            work,
            ex,
            inc,
            r(740, 200, 640, 660)
        ));
        assert!(!is_strict_bidirectional_improvement(
            work,
            ex,
            inc,
            r(960, 166, 640, 660)
        ));
        let prep = prepare_monitor_placement(work, &[snap(1, ex, DisplayState::Normal)]).unwrap();
        assert_eq!(
            select_first_placement(&prep, r(960, 166, 640, 660)),
            FirstPlacementDecision::InvalidInput
        );
    }

    #[test]
    fn already_fits_micro_gain_no_space_and_side_by_side() {
        let (work, ex) = (r(0, 0, 1440, 900), r(0, 0, 600, 800));
        let prep = prepare_monitor_placement(work, &[snap(1, ex, DisplayState::Normal)]).unwrap();
        assert_eq!(
            select_first_placement(&prep, r(620, 0, 600, 800)),
            FirstPlacementDecision::AlreadyFits
        );
        let FirstPlacementDecision::MoveTo(side) =
            select_first_placement(&prep, r(200, 0, 600, 800))
        else {
            panic!("expected side-by-side MoveTo");
        };
        assert_eq!(rect_intersection(ex, side), None);
        assert_eq!(side, r(600, 0, 600, 800));

        // 仅能多露 6px 时拒绝微移；existing 占满工作区时无安全放置空间。
        let prep_tight =
            prepare_monitor_placement(work, &[snap(1, r(0, 0, 1434, 900), DisplayState::Normal)])
                .unwrap();
        assert_eq!(
            select_first_placement(&prep_tight, r(100, 0, 1334, 900)),
            FirstPlacementDecision::NoMeaningfulGain
        );
        let prep_full =
            prepare_monitor_placement(work, &[snap(1, work, DisplayState::Normal)]).unwrap();
        assert_eq!(
            select_first_placement(&prep_full, r(100, 100, 1240, 700)),
            FirstPlacementDecision::NoSafePlacement
        );
    }

    #[test]
    fn prepare_monitor_placement_skip_reasons() {
        let work = r(0, 0, 1440, 900);
        assert_eq!(
            prepare_monitor_placement(r(0, 0, 0, 900), &[]),
            Err(PrepareSkipReason::InvalidWorkArea)
        );
        assert_eq!(
            prepare_monitor_placement(work, &[]),
            Err(PrepareSkipReason::NoExistingWindow)
        );
        let (a, b) = (
            snap(1, r(0, 0, 400, 400), DisplayState::Normal),
            snap(2, r(500, 0, 400, 400), DisplayState::Normal),
        );
        assert_eq!(
            prepare_monitor_placement(work, &[a, b]),
            Err(PrepareSkipReason::MultipleExistingWindows)
        );
        assert_eq!(
            prepare_monitor_placement(work, &[snap(1, work, DisplayState::Maximized)]),
            Err(PrepareSkipReason::ExistingNotNormal)
        );
        assert_eq!(
            prepare_monitor_placement(work, &[snap(1, r(-10, 0, 400, 400), DisplayState::Normal)]),
            Err(PrepareSkipReason::ExistingOutsideWorkArea)
        );
    }

    #[test]
    fn similar_gain_prefers_shorter_move() {
        // 水平移动 200px 释放 100_000，垂直移动 208px 释放 104_000（差值 4_000 <= 250_000 * 5%）。
        let prep = prepare_monitor_placement(
            r(0, 0, 1000, 1004),
            &[snap(1, r(0, 0, 800, 800), DisplayState::Normal)],
        )
        .unwrap();
        assert_eq!(
            select_first_placement(&prep, r(300, 296, 500, 500)),
            FirstPlacementDecision::MoveTo(r(500, 296, 500, 500))
        );
    }

    #[test]
    fn near_move_within_tolerance_beats_far_side_by_side() {
        // Codex R4 复现：左移 100px 释放 96.15%，远端并排右移 1336px 仅多释放 3.85%（<= 5%）。
        let prep = prepare_monitor_placement(
            r(0, 0, 2200, 1000),
            &[snap(1, r(636, 100, 800, 800), DisplayState::Normal)],
        )
        .unwrap();
        assert_eq!(
            select_first_placement(&prep, r(100, 100, 640, 800)),
            FirstPlacementDecision::MoveTo(r(0, 100, 640, 800))
        );
    }

    #[test]
    fn clearly_better_side_by_side_beats_partial_near_move() {
        // 左移 200px 仅释放 83.33%（距并排差 16.67% > 5%），仍应选择右侧并排完全分离。
        let prep = prepare_monitor_placement(
            r(0, 0, 2200, 1000),
            &[snap(1, r(600, 100, 800, 800), DisplayState::Normal)],
        )
        .unwrap();
        assert_eq!(
            select_first_placement(&prep, r(200, 100, 640, 800)),
            FirstPlacementDecision::MoveTo(r(1400, 100, 640, 800))
        );
    }

    #[test]
    fn negative_coordinate_secondary_monitor_works() {
        // 副屏位于主屏左上（负坐标工作区）时，预计算与双向严格缩减判定均须正确。
        let work = r(-1440, -900, 1440, 900);
        let ex = r(-1360, -740, 880, 680);
        let inc = r(-1060, -734, 640, 660);
        let prep = prepare_monitor_placement(work, &[snap(1, ex, DisplayState::Normal)]).unwrap();
        let FirstPlacementDecision::MoveTo(target) = select_first_placement(&prep, inc) else {
            panic!("expected MoveTo on negative-coordinate monitor");
        };
        assert_eq!((target.width, target.height), (640, 660));
        assert!(
            contains(work, target) && is_strict_bidirectional_improvement(work, ex, inc, target)
        );
        // 负坐标下新遮挡同样必须被拒绝。
        assert!(!is_strict_bidirectional_improvement(
            work,
            ex,
            inc,
            r(-700, -776, 640, 660)
        ));
    }
}
