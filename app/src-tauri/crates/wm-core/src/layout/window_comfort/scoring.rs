//! 尺寸与位置分开判断。先比较就近修正，再看其他可行档位是否值得改变。
//! 同样的输入条件下把建议框再算一次，应当停在原处。

use crate::frame_geometry::Rect;
use crate::layout::Size;

use super::candidates::{CandidateSize, PreparedPlan};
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

/// 尺寸舒适度纯评分（0..=1000，无应用名或单一固定比例假设）。
fn score_size(
    size: Size,
    work_area_size: Size,
    dpi: u32,
    active_preferred_band: Option<SizeBand>,
    preference: UserPreference,
) -> i32 {
    let lw = i64::from(px_to_logical(size.width, dpi));
    let lh = i64::from(px_to_logical(size.height, dpi));
    let work_area_px = (i64::from(work_area_size.width) * i64::from(work_area_size.height)).max(1);
    let area_permille = (i64::from(size.width) * i64::from(size.height) * 1000) / work_area_px;

    // 1. 逻辑有效尺寸：避免缩成窄条或过矮，也不鼓励无意义贴满。
    let logical_score =
        plateau_score(lw, 520, 1520, 520, 130) + plateau_score(lh, 380, 1080, 420, 130);

    // 2. 宽容的宽高比平台（0.70..=1.95 均属舒适区，避免把所有窗口拉成同一比例）。
    let ratio_milli = (lw * 1000) / lh.max(1);
    let ratio_score = plateau_score(ratio_milli, 700, 1950, 900, 220);

    // 3. 工作区留白与覆盖率平衡。
    let (cov_lo, cov_hi) = coverage_plateau_permille(preference.density_bias);
    let coverage_score = plateau_score(area_permille, cov_lo, cov_hi, 380, 260);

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

    logical_score + ratio_score + coverage_score + comfort_score + target_score
}

/// 某尺寸在工作区内的规范舒适位置锚点（幂等不动点）。
fn ideal_position(size: Size, work_area: Rect, preference: UserPreference) -> Rect {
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

fn choose_position(input: &ComfortInput, size: Size) -> Rect {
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
    let free_x = i64::from(area.width - size.width);
    let free_y = i64::from(area.height - size.height);
    let threshold = logical_to_px(MIN_MOVE_DIPS, input.dpi) as u32;
    if input.preference.prefer_centered_transient {
        let center = ideal_position(size, area, input.preference);
        return if frame.x.abs_diff(center.x).max(frame.y.abs_diff(center.y)) >= threshold {
            center
        } else {
            frame
        };
    }
    let x = area.x
        + m.left
            .clamp((free_x * 35 / 100) as i32, (free_x * 65 / 100) as i32);
    let y = area.y + m.top.clamp((free_y * 28 / 100) as i32, (free_y / 2) as i32);
    let dx = x.abs_diff(frame.x);
    let dy = y.abs_diff(frame.y);
    if dx.min(dy) < threshold {
        frame
    } else if dx < dy {
        Rect { x, ..frame }
    } else {
        Rect { y, ..frame }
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
pub(crate) fn evaluate_prepared(input: &ComfortInput, plan: PreparedPlan) -> ComfortResult {
    let (verified, nearest, active_preferred_band, candidates, usable_options) = match plan {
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
            usable_options,
        } => (
            verified,
            nearest,
            active_preferred_band,
            candidates,
            usable_options,
        ),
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
    let chosen = if !verified && nearest.size != current {
        best
    } else if protect || best_score - nearest_score < MIN_SIZE_GAIN {
        nearest
    } else {
        best
    };

    let frame = if chosen.size == nearest.size {
        choose_position(input, chosen.size)
    } else {
        ideal_position(chosen.size, input.work_area, preference)
    };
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
    } else if chosen.size == current {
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
