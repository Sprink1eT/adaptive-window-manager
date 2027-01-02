//! 尺寸与位置分开判断。先比较就近修正，再看其他可行档位是否值得改变。
//! 同样的输入条件下把建议框再算一次，应当停在原处。

mod growth;
mod narrow;

use crate::frame_geometry::Rect;
use crate::layout::Size;

use super::candidates::{build_usable_options, closer_sizes, CandidateSize, PreparedPlan};
use super::{
    frame_inside_work_area, logical_to_px, px_to_logical, work_area_margins, ComfortInput,
    ComfortResult, DecisionKind, DensityBias, EvidenceSufficiency, ReasonCode, SizeBand,
    UserPreference,
};

/// 触发改尺寸所需的最小原始舒适度收益（防止微小变化反复缩放）。
const MIN_SIZE_GAIN: i32 = 85;
/// 主动改善位置时，忽略无需专门挪动的差距（逻辑 DIPs）。
const MIN_MOVE_DIPS: i32 = 24;
/// 判定为严重贴边的边缘留白阈值（逻辑 DIPs）。
const EDGE_CRAMP_DIPS: i32 = 16;

fn size_in_band(size: Size, band: SizeBand) -> bool {
    size.width >= band.min.width
        && size.width <= band.max.width
        && size.height >= band.min.height
        && size.height <= band.max.height
}

/// 平台期函数：值落在 `[low, high]` 内得满分，外侧按距离线性衰减。
fn plateau_score(value: i64, low: i64, high: i64, falloff: i64, max_score: i32) -> i32 {
    if value >= low && value <= high {
        return max_score;
    }
    let dist = if value < low {
        low - value
    } else {
        value - high
    };
    let penalty = (dist * i64::from(max_score) / falloff.max(1)).min(i64::from(max_score));
    max_score - penalty as i32
}

/// 覆盖率（千分比）目标平台期，随用户留白偏好平移但保持足够宽的舒适带。
fn coverage_plateau_permille(bias: DensityBias) -> (i64, i64) {
    match bias {
        DensityBias::Compact => (280, 500),
        DensityBias::Adaptive => (380, 680),
        DensityBias::Spacious => (500, 820),
    }
}

const AXIS_POINTS: i32 = 130;
const RATIO_POINTS: i32 = 220;
const MIN_WIDTH_DIP: i32 = 520;
const MAX_WIDTH_DIP: i32 = 1520;
const MAX_HEIGHT_DIP: i32 = 1080;
const MAX_RATIO_MILLI: i64 = 1950;
const COVERAGE_POINTS: i32 = 260;
const FULL_VISUAL_SCORE: i32 = 2 * AXIS_POINTS + RATIO_POINTS + COVERAGE_POINTS;

/// 仅比较默认外观分，沿用现有整除舍入。达到满分也不能证明应用内容完整。
pub(super) fn full_visual_score(size: Size, input: &ComfortInput) -> bool {
    score_size(
        size,
        Size::of(input.work_area),
        input.dpi,
        None,
        Default::default(),
    ) == FULL_VISUAL_SCORE
}

/// 有效宽、有效高、比例、覆盖率。试调逐项比较，避免一项的提高掩盖另一项的退步。
pub(super) fn visual_scores(
    size: Size,
    work_area_size: Size,
    dpi: u32,
    density_bias: DensityBias,
) -> [i32; 4] {
    let lw = i64::from(px_to_logical(size.width, dpi));
    let lh = i64::from(px_to_logical(size.height, dpi));
    let work_area_px = (i64::from(work_area_size.width) * i64::from(work_area_size.height)).max(1);
    // 候选尺寸已裁入工作区，商最多为 1000，但面积乘千的中间值可能超过 i64。
    let area_px = i64::from(size.width) * i64::from(size.height);
    let area_permille = (i128::from(area_px) * 1000 / i128::from(work_area_px)) as i64;

    // 1. 逻辑有效尺寸：避免缩成窄条或过矮，也不鼓励无意义贴满。
    let width_score = plateau_score(
        lw,
        MIN_WIDTH_DIP.into(),
        MAX_WIDTH_DIP.into(),
        520,
        AXIS_POINTS,
    );
    let height_score = plateau_score(lh, 380, MAX_HEIGHT_DIP.into(), 420, AXIS_POINTS);

    // 2. 宽容的宽高比平台（0.70..=1.95 均属舒适区，避免把所有窗口拉成同一比例）。
    let ratio_milli = (lw * 1000) / lh.max(1);
    let ratio_score = plateau_score(ratio_milli, 700, MAX_RATIO_MILLI, 900, RATIO_POINTS);

    // 3. 工作区留白与覆盖率平衡。
    let (cov_lo, cov_hi) = coverage_plateau_permille(density_bias);
    let coverage_score = plateau_score(area_permille, cov_lo, cov_hi, 380, COVERAGE_POINTS);
    [width_score, height_score, ratio_score, coverage_score]
}

/// 尺寸舒适度纯评分（0..=1000，无应用名或单一固定比例假设）。
fn score_size(
    size: Size,
    work_area_size: Size,
    dpi: u32,
    active_preferred_band: Option<SizeBand>,
    preference: UserPreference,
) -> i32 {
    let visual = visual_scores(size, work_area_size, dpi, preference.density_bias);
    // 两种依据独立计分。明确偏好不能覆盖硬约束，也不应因已有舒适区间而失效。
    let comfort_score = active_preferred_band.map_or(0, |band| {
        let dw = size
            .width
            .abs_diff(size.width.clamp(band.min.width, band.max.width));
        let dh = size
            .height
            .abs_diff(size.height.clamp(band.min.height, band.max.height));
        let distance = i64::from(dw) * 1000 / i64::from(work_area_size.width)
            + i64::from(dh) * 1000 / i64::from(work_area_size.height);
        plateau_score(distance, 0, 0, 420, 140)
    });
    let target_score = if preference
        .target_band
        .is_some_and(|band| size_in_band(size, band))
    {
        120
    } else {
        0
    };

    visual.iter().sum::<i32>() + comfort_score + target_score
}

/// 某尺寸在工作区内的规范舒适位置锚点（幂等不动点）。
pub(super) fn ideal_position(size: Size, work_area: Rect, preference: UserPreference) -> Rect {
    let free_x = (i64::from(work_area.width) - i64::from(size.width)).max(0);
    let free_y = (i64::from(work_area.height) - i64::from(size.height)).max(0);
    let offset_x = free_x / 2;
    // 短暂用途窗口居中，常规窗口略微偏上（约 38%）以贴合自然视觉重心。
    let offset_y = if preference.prefer_centered_transient {
        free_y / 2
    } else {
        (free_y * 38) / 100
    };
    Rect {
        x: (i64::from(work_area.x) + offset_x) as i32,
        y: (i64::from(work_area.y) + offset_y) as i32,
        width: size.width,
        height: size.height,
    }
}

fn balanced_position(frame: Rect, area: Rect) -> Rect {
    let free_x = i64::from(area.width - frame.width);
    let free_y = i64::from(area.height - frame.height);
    let m = work_area_margins(frame, area);
    Rect {
        x: area.x
            + m.left
                .clamp((free_x * 35 / 100) as i32, (free_x * 65 / 100) as i32),
        y: area.y + m.top.clamp((free_y * 28 / 100) as i32, (free_y / 2) as i32),
        ..frame
    }
}

fn choose_position(input: &ComfortInput, size: Size, slack: i32, room: i32) -> Rect {
    let area = input.work_area;
    let frame = Rect {
        width: size.width,
        height: size.height,
        ..input.current_frame
    };
    if !frame_inside_work_area(frame, area) {
        return Rect {
            x: frame.x.clamp(area.x, area.x + area.width - size.width),
            y: frame.y.clamp(area.y, area.y + area.height - size.height),
            ..frame
        };
    }

    let m = work_area_margins(frame, area);
    let edge = logical_to_px(EDGE_CRAMP_DIPS, input.dpi);
    let min_x = m.left.min(m.right);
    let min_y = m.top.min(m.bottom);
    if min_x.min(min_y) <= edge {
        // 贴边可能是有意对齐，越界刚移回的窗口也应停住。仅在两向都挤到角落、
        // 又未对齐边界时补足留白，不因此把整扇窗口搬至中央。
        if min_x > 0
            && min_y > 0
            && min_x < edge
            && min_y < edge
            && area.width - size.width >= edge * 2
            && area.height - size.height >= edge * 2
        {
            return Rect {
                x: frame
                    .x
                    .clamp(area.x + edge, area.x + area.width - size.width - edge),
                y: frame
                    .y
                    .clamp(area.y + edge, area.y + area.height - size.height - edge),
                ..frame
            };
        }
        return frame;
    }

    // 单侧偏移可能是用户刻意靠左或靠右。常规窗口只需有一轴平衡，
    // 两轴都偏离时选更短的一次平移，直接落到该轴的舒适边界。
    let threshold = logical_to_px(MIN_MOVE_DIPS, input.dpi) as u32;
    if input.preference.prefer_centered_transient {
        let center = ideal_position(size, area, input.preference);
        return if frame.x.abs_diff(center.x).max(frame.y.abs_diff(center.y)) >= threshold {
            center
        } else {
            frame
        };
    }
    let Rect { x, y, .. } = balanced_position(frame, area);
    let dx = x.abs_diff(frame.x);
    let dy = y.abs_diff(frame.y);
    // 只放宽原来的平衡带。保持原选轴，并且最多移到放宽后的边界。
    // 超宽屏另有可保留的侧边空间，它与原来的微移容差取大，不叠加。
    let within = dx.min(dy).saturating_sub(slack as u32) < threshold;
    let slack = slack.max(room);
    if within || dx.min(dy) <= room as u32 {
        frame
    } else if dx < dy {
        Rect {
            x: x - (x - frame.x).signum() * slack,
            ..frame
        }
    } else {
        Rect {
            y: y - (y - frame.y).signum() * slack,
            ..frame
        }
    }
}

fn pick_best_candidate(
    candidates: &[CandidateSize],
    current_size: Size,
    work_area_size: Size,
    dpi: u32,
    active_preferred_band: Option<SizeBand>,
    preference: UserPreference,
) -> (CandidateSize, i32) {
    candidates
        .iter()
        .copied()
        .map(|cand| {
            let score = score_size(
                cand.size,
                work_area_size,
                dpi,
                active_preferred_band,
                preference,
            );
            (cand, score)
        })
        .max_by_key(|(cand, score)| {
            // 同分时优先保持接近原尺寸，确保确定性与低扰动。
            let dw = (i64::from(cand.size.width) - i64::from(current_size.width)).abs();
            let dh = (i64::from(cand.size.height) - i64::from(current_size.height)).abs();
            (*score, -(dw + dh), -cand.size.width, -cand.size.height)
        })
        .expect("feasible plan always contains at least one candidate")
}

fn build_result(
    input: &ComfortInput,
    decision: DecisionKind,
    evidence: EvidenceSufficiency,
    recommended_frame: Rect,
    usable_options: Vec<super::FlexibleSizeOption>,
    reason_code: ReasonCode,
    reason_summary: String,
) -> ComfortResult {
    ComfortResult {
        decision,
        evidence,
        original_frame: input.current_frame,
        recommended_frame,
        original_margins: work_area_margins(input.current_frame, input.work_area),
        recommended_margins: work_area_margins(recommended_frame, input.work_area),
        usable_options,
        reason_code,
        reason_summary,
    }
}

/// 执行尺寸与位置综合评估并返回结果。
pub(crate) fn evaluate_prepared(
    input: &ComfortInput,
    plan: PreparedPlan,
    less_resize: bool,
) -> ComfortResult {
    let (verified, nearest, active_preferred_band, mut candidates) = match plan {
        PreparedPlan::Conflict { reason_summary } => {
            return build_result(
                input,
                DecisionKind::CannotFitOrConflict,
                EvidenceSufficiency::Conflicting,
                input.current_frame,
                Vec::new(),
                ReasonCode::ConflictingConstraints,
                reason_summary,
            )
        }
        PreparedPlan::Feasible {
            verified,
            nearest,
            active_preferred_band,
            candidates,
        } => (verified, nearest, active_preferred_band, candidates),
    };
    let area = Size {
        width: input.work_area.width,
        height: input.work_area.height,
    };
    let current = Size {
        width: input.current_frame.width,
        height: input.current_frame.height,
    };
    let evidence = if verified {
        EvidenceSufficiency::Sufficient
    } else {
        EvidenceSufficiency::InsufficientVisualOnly
    };
    let mut preference = input.preference;
    if !verified {
        preference.target_band = None;
    }
    // 原样不可行时以最近合法尺寸为同分参照，复算该尺寸时不会换一个判定基准。
    let (best, best_score) = pick_best_candidate(
        &candidates,
        nearest.size,
        area,
        input.dpi,
        active_preferred_band,
        preference,
    );
    let nearest_score = score_size(
        nearest.size,
        area,
        input.dpi,
        active_preferred_band,
        preference,
    );
    let comfortable = active_preferred_band.is_some_and(|band| size_in_band(nearest.size, band));
    let hits_target = |size| {
        preference
            .target_band
            .is_some_and(|band| size_in_band(size, band))
    };
    // 美观分不能推翻已经舒适的尺寸。仅在有明确可行的相反偏好时再作比较。
    let protect = hits_target(nearest.size) || (comfortable && !hits_target(best.size));
    // 展示条件未知时也先比较就近修正。只超出工作区 1 px 不应强制切到预设比例。
    let chosen = if protect || best_score - nearest_score < MIN_SIZE_GAIN {
        nearest
    } else {
        // 先按原门槛决定是否改尺寸。只替换同分且同样符合用户偏好的结果，
        // 复算时它自己就是最近的合法尺寸，固定档位没有更高分。
        let closer = active_preferred_band
            .and_then(|band| closer_sizes(input, current, best, band))
            .into_iter()
            .flatten()
            .filter(|&size| {
                size != best.size
                    && hits_target(size) == hits_target(best.size)
                    && score_size(size, area, input.dpi, active_preferred_band, preference)
                        == best_score
            })
            .min_by_key(|s| s.width.abs_diff(current.width) + s.height.abs_diff(current.height));
        if let Some(size) = closer {
            // 重叠尺寸可能已被另一布局先采样。只让本次改选的档位跟随胜出组。
            let chosen = CandidateSize { size, ..best };
            candidates.retain(|c| c.size != size);
            candidates.push(chosen);
            chosen
        } else {
            best
        }
    };
    let usable_options = if verified {
        build_usable_options(&candidates, area, input.dpi)
    } else {
        Vec::new()
    };

    let visual_only = !verified && input.preference == UserPreference::default();
    // 仅看外框且起点未满分时，保留同为满分的全部参考，供尺寸和位置共同使用。
    let has_reference =
        visual_only && best_score == FULL_VISUAL_SCORE && nearest_score < best_score;
    if has_reference {
        candidates.retain(|c| full_visual_score(c.size, input));
    }
    let mut frame = if chosen.size == nearest.size {
        // 不改变为满足应用下限或工作区而修正尺寸时的位置处理。
        let slack = if has_reference && current == nearest.size {
            growth::position_slack(input, current, nearest_score, &candidates)
        } else {
            0
        };
        let room = if visual_only && !has_reference && current == nearest.size {
            narrow::position_room(input, input.current_frame, best_score - nearest_score)
        } else {
            0
        };
        choose_position(input, chosen.size, slack, room)
    } else {
        ideal_position(chosen.size, input.work_area, preference)
    };
    if visual_only && chosen.size != nearest.size {
        // 先确定各自的目标，再一起收敛。对已经减量的结果重新试调会在刚到满分时换档。
        let base = frame;
        if less_resize {
            frame = super::trial::closer_frame(input, base).unwrap_or(base);
        }
        if has_reference {
            frame = growth::ease(input, nearest.size, &candidates, base, frame, less_resize);
        }
    } else if visual_only && best_score < FULL_VISUAL_SCORE {
        frame = narrow::widen(
            input,
            frame,
            &candidates,
            best.size,
            best_score,
            nearest_score,
        );
    }
    let (decision, code, summary) = if frame == input.current_frame {
        let (code, reason) = if !verified {
            (
                ReasonCode::VisualOnlyWithinUnknown,
                "展示条件未知，暂时保留原样。",
            )
        } else if comfortable {
            (
                ReasonCode::AlreadyComfortable,
                "当前尺寸在已核实的舒适区间内，保持原样。",
            )
        } else {
            (
                ReasonCode::NoSignificantGain,
                "当前尺寸可用，继续调整的收益有限，保持原样。",
            )
        };
        (DecisionKind::KeepOriginal, code, reason.to_string())
    } else if Size::of(frame) == current {
        let (code, reason) = if !frame_inside_work_area(input.current_frame, input.work_area) {
            (
                ReasonCode::ClampedIntoWorkArea,
                "窗口部分越界，仅将超出的部分移回工作区，保留原宽高。",
            )
        } else {
            (
                ReasonCode::PositionOnlyImproved,
                "保留原宽高，仅调整位置以改善留白与平衡。",
            )
        };
        (DecisionKind::AdjustPositionOnly, code, reason.to_string())
    } else if !verified {
        (
            DecisionKind::VisualSuggestionOnly,
            ReasonCode::VisualOnlyUnknownConstraints,
            "展示条件未知，仅提供视觉建议，无法确认调整后内容是否完整。".to_string(),
        )
    } else {
        let label = chosen
            .coupled_label
            .map_or(String::new(), |l| format!("（{}）", l));
        let (code, reason) = if nearest.size == current {
            (
                ReasonCode::AdjustedForComfort,
                "在可用范围内调整尺寸，改善留白或匹配偏好",
            )
        } else if nearest.size.width > current.width || nearest.size.height > current.height {
            (
                ReasonCode::ExpandedForUsability,
                "原尺寸不足，扩大到符合展示要求的尺寸",
            )
        } else {
            (
                ReasonCode::AdjustedForComfort,
                "原尺寸超出可用范围，收回到符合展示要求的尺寸",
            )
        };
        (
            DecisionKind::AdjustSizeAndPosition,
            code,
            format!("{reason}{label}。"),
        )
    };
    build_result(
        input,
        decision,
        evidence,
        frame,
        usable_options,
        code,
        summary,
    )
}

#[test]
fn preserve_one_side_only_on_a_legal_tie() {
    use crate::layout::window_comfort::{
        evaluate_window_comfort, CoupledSizeOption, DisplayConstraints, VerifiedDisplayConstraints,
    };
    let sz = |width, height| Size { width, height };
    let rect = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    let layout = |min, max, label| CoupledSizeOption { min, max, label };
    let groups = vec![
        layout(sz(720, 800), sz(920, 960), "列表"),
        layout(sz(1240, 700), sz(1500, 840), "多栏"),
    ];
    let overlap = vec![
        layout(sz(1200, 940), sz(1360, 980), "A"),
        layout(sz(1080, 680), sz(1480, 980), "B"),
        layout(sz(720, 720), sz(840, 830), "C"),
    ];
    let band = |w, h, max| SizeBand {
        min: sz(w, h),
        max: sz(1360, max),
    };
    let current = rect(540, 80, 760, 900);
    let short = rect(540, 80, 760, 700);
    let tall = rect(530, 40, 760, 980);
    let comfort = band(1200, 720, 920);
    for (current_frame, band, coupled_options, expected, label) in [
        // 与原建议 1280 × 820 同分，保留高度并减少扩宽。
        (current, comfort, vec![], sz(1200, 900), None),
        // 不能把列表的高度套给多栏。
        (current, comfort, groups, sz(1240, 840), Some("多栏")),
        // 1080 × 700 丢分，但沿用原建议宽度 1130 时可保留原高。
        (short, band(1080, 680, 920), vec![], sz(1130, 700), None),
        // A 先取样了这个尺寸，但同分修正来自 B，理由和唯一可用档位都应标 B。
        (
            tall,
            band(1200, 720, 940),
            overlap,
            sz(1200, 940),
            Some("B"),
        ),
    ] {
        let mut input = ComfortInput {
            work_area: rect(0, 0, 1920, 1080),
            current_frame,
            dpi: 96,
            app_min_size: Some(sz(640, 400)),
            display_constraints: DisplayConstraints::Verified(VerifiedDisplayConstraints {
                min_usable: sz(720, 440),
                max_useful: Some(sz(1540, 1010)),
                preferred_band: Some(band),
                coupled_options,
            }),
            preference: UserPreference::default(),
        };
        let result = evaluate_window_comfort(&input).unwrap();
        assert_eq!(Size::of(result.recommended_frame), expected);
        let mut matches = result
            .usable_options
            .iter()
            .filter(|opt| opt.size == expected);
        assert_eq!(matches.next().unwrap().coupled_label, label);
        assert!(matches.next().is_none());
        if let Some(label) = label {
            assert!(result.reason_summary.contains(label));
        }
        input.current_frame = result.recommended_frame;
        assert_eq!(
            evaluate_window_comfort(&input).unwrap().decision,
            DecisionKind::KeepOriginal
        );
    }
}
