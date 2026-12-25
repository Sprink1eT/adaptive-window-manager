//! 尺寸评分、位置评分、舒适平台期迟滞与幂等决策。
//!
//! 关键不变量：
//! - 尺寸与位置分开评估；当前尺寸已可用且收益低于 `MIN_SIZE_GAIN` 时锁定原尺寸。
//! - 只要决定移动或缩放，目标位置固定落在该尺寸的规范舒适锚点 `ideal_position`，
//!   因此用 `recommended_frame` 再次调用必然返回 `KeepOriginal`（零漂移、无振荡）。

use crate::frame_geometry::Rect;
use crate::layout::Size;

use super::candidates::{CandidateSize, CoupledBox, PreparedPlan};
use super::{
    frame_inside_work_area, logical_to_px, px_to_logical, work_area_margins, ComfortInput,
    ComfortResult, DecisionKind, DensityBias, EvidenceSufficiency, ReasonCode, SizeBand,
    UserPreference,
};

/// 触发改尺寸所需的最小原始舒适度收益（防止微小变化反复缩放）。
const MIN_SIZE_GAIN: i32 = 85;
/// 触发仅改位置所需的最小位置分数收益。
const MIN_POSITION_GAIN: i32 = 90;
/// 非贴边窗口触发仅改位置所需的更高收益门槛。
const MIN_STRONG_POSITION_GAIN: i32 = 170;
/// 触发移动所需的最小曼哈顿像素距离（逻辑 DIPs）。
const MIN_MOVE_DIPS: i32 = 24;
/// 判定为严重贴边的边缘留白阈值（逻辑 DIPs）。
const EDGE_CRAMP_DIPS: i32 = 16;

fn is_size_feasible(
    size: Size,
    effective_min: Size,
    effective_max: Size,
    valid_coupled: &[CoupledBox],
) -> bool {
    if size.width < effective_min.width
        || size.height < effective_min.height
        || size.width > effective_max.width
        || size.height > effective_max.height
    {
        return false;
    }
    if valid_coupled.is_empty() {
        return true;
    }
    valid_coupled.iter().any(|group| group.contains(size))
}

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

    // 4. 区间对齐：已核实舒适带优先，其次用户偏好区间。
    let band_score = if let Some(band) = active_preferred_band {
        let mid_w = (i64::from(band.min.width) + i64::from(band.max.width)) / 2;
        let mid_h = (i64::from(band.min.height) + i64::from(band.max.height)) / 2;
        if size_in_band(size, band) {
            260
        } else {
            let dw = (i64::from(size.width) - mid_w).abs();
            let dh = (i64::from(size.height) - mid_h).abs();
            let norm = (dw * 1000 / i64::from(work_area_size.width).max(1))
                + (dh * 1000 / i64::from(work_area_size.height).max(1));
            (260 - (norm / 3).min(260)) as i32
        }
    } else if let Some(target) = preference.target_band {
        if size_in_band(size, target) {
            180
        } else {
            60
        }
    } else {
        160
    };

    logical_score + ratio_score + coverage_score + band_score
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

/// 位置舒适度纯评分（0..=1000）。
fn score_position(frame: Rect, work_area: Rect, dpi: u32, preference: UserPreference) -> i32 {
    let m = work_area_margins(frame, work_area);
    let inside = m.left >= 0 && m.top >= 0 && m.right >= 0 && m.bottom >= 0;
    let containment = if inside { 400 } else { 0 };

    // 左右对称平衡（小幅偏差不扣分）。
    let h_diff = (i64::from(m.left) - i64::from(m.right)).abs();
    let h_score = plateau_score(
        h_diff,
        0,
        i64::from(logical_to_px(32, dpi)),
        i64::from(work_area.width.max(1) / 2),
        250,
    );

    // 垂直视觉重心：居中或略偏上均在平台内。
    let free_y = (i64::from(work_area.height) - i64::from(frame.height)).max(1);
    let top_permille = (i64::from(m.top).max(0) * 1000) / free_y;
    let (vy_lo, vy_hi) = if preference.prefer_centered_transient {
        (430, 570)
    } else {
        (280, 500)
    };
    let v_score = plateau_score(top_permille, vy_lo, vy_hi, 420, 200);

    // 四边呼吸空间：有余量时避免死贴工作区边缘。
    let cramp_px = logical_to_px(EDGE_CRAMP_DIPS, dpi);
    let min_margin = m.left.min(m.top).min(m.right).min(m.bottom);
    let free_x = i64::from(work_area.width) - i64::from(frame.width);
    let can_breathe = free_x >= i64::from(cramp_px * 2) && free_y >= i64::from(cramp_px * 2);
    let breath_score = if !can_breathe || min_margin >= cramp_px {
        150
    } else if min_margin >= 0 {
        (min_margin * 150) / cramp_px.max(1)
    } else {
        0
    };

    containment + h_score + v_score + breath_score
}

fn is_edge_cramped(frame: Rect, work_area: Rect, dpi: u32) -> bool {
    let cramp_px = logical_to_px(EDGE_CRAMP_DIPS, dpi);
    let free_x = i64::from(work_area.width) - i64::from(frame.width);
    let free_y = i64::from(work_area.height) - i64::from(frame.height);
    if free_x < i64::from(cramp_px * 2) && free_y < i64::from(cramp_px * 2) {
        return false;
    }
    let m = work_area_margins(frame, work_area);
    let h_cramped = free_x >= i64::from(cramp_px * 2) && (m.left < cramp_px || m.right < cramp_px);
    let v_cramped = free_y >= i64::from(cramp_px * 2) && (m.top < cramp_px || m.bottom < cramp_px);
    h_cramped || v_cramped
}

fn manhattan_dips(a: Rect, b: Rect, dpi: u32) -> i32 {
    let dx = (i64::from(a.x) - i64::from(b.x)).abs() as i32;
    let dy = (i64::from(a.y) - i64::from(b.y)).abs() as i32;
    px_to_logical(dx.saturating_add(dy), dpi)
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
    match plan {
        PreparedPlan::Conflict { reason_summary } => build_result(
            input,
            DecisionKind::CannotFitOrConflict,
            EvidenceSufficiency::Conflicting,
            input.current_frame,
            Vec::new(),
            ReasonCode::ConflictingConstraints,
            reason_summary,
        ),
        PreparedPlan::Feasible {
            verified,
            effective_min,
            effective_max,
            active_preferred_band,
            valid_coupled,
            candidates,
            usable_options,
        } => {
            let work_area_size = Size {
                width: input.work_area.width,
                height: input.work_area.height,
            };
            let current_size = Size {
                width: input.current_frame.width,
                height: input.current_frame.height,
            };
            let evidence = if verified {
                EvidenceSufficiency::Sufficient
            } else {
                EvidenceSufficiency::InsufficientVisualOnly
            };
            let inside = frame_inside_work_area(input.current_frame, input.work_area);
            let current_feasible =
                is_size_feasible(current_size, effective_min, effective_max, &valid_coupled);

            let (best_cand, best_score) = pick_best_candidate(
                &candidates,
                current_size,
                work_area_size,
                input.dpi,
                active_preferred_band,
                input.preference,
            );
            let best_rect = ideal_position(best_cand.size, input.work_area, input.preference);

            // 若当前尺寸已满足全部硬约束，先评估“保持原尺寸 / 仅改位置”。
            if current_feasible {
                let current_score = score_size(
                    current_size,
                    work_area_size,
                    input.dpi,
                    active_preferred_band,
                    input.preference,
                );
                let size_gain = best_score - current_score;
                let in_preferred =
                    active_preferred_band.is_some_and(|band| size_in_band(current_size, band));

                // 舒适平台期迟滞：收益不够大或已在已核实舒适带内时，不改动宽高。
                if best_cand.size == current_size
                    || size_gain < MIN_SIZE_GAIN
                    || (verified && in_preferred && size_gain < MIN_SIZE_GAIN * 2)
                {
                    let ideal_same_size =
                        ideal_position(current_size, input.work_area, input.preference);
                    if !inside {
                        let (decision, code, summary) = if verified {
                            (
                                DecisionKind::AdjustPositionOnly,
                                ReasonCode::ClampedIntoWorkArea,
                                "当前尺寸可用但部分越界，保持原宽高并移回工作区内。".to_string(),
                            )
                        } else {
                            (
                                DecisionKind::AdjustPositionOnly,
                                ReasonCode::ClampedIntoWorkArea,
                                "当前窗口越界；展示约束未知，仅保持原宽高移回工作区内。"
                                    .to_string(),
                            )
                        };
                        return build_result(
                            input,
                            decision,
                            evidence,
                            ideal_same_size,
                            usable_options,
                            code,
                            summary,
                        );
                    }

                    let pos_now = score_position(
                        input.current_frame,
                        input.work_area,
                        input.dpi,
                        input.preference,
                    );
                    let pos_ideal = score_position(
                        ideal_same_size,
                        input.work_area,
                        input.dpi,
                        input.preference,
                    );
                    let pos_gain = pos_ideal - pos_now;
                    let move_dips = manhattan_dips(input.current_frame, ideal_same_size, input.dpi);
                    let cramped = is_edge_cramped(input.current_frame, input.work_area, input.dpi);

                    if move_dips >= MIN_MOVE_DIPS
                        && ((cramped && pos_gain >= MIN_POSITION_GAIN)
                            || pos_gain >= MIN_STRONG_POSITION_GAIN)
                    {
                        let summary = if verified {
                            "当前尺寸已在可用范围内，仅调整位置以改善留白与平衡。".to_string()
                        } else {
                            "展示约束未知；仅作视觉位置微调以避开贴边，不代表尺寸已核实舒适。"
                                .to_string()
                        };
                        return build_result(
                            input,
                            DecisionKind::AdjustPositionOnly,
                            evidence,
                            ideal_same_size,
                            usable_options,
                            ReasonCode::PositionOnlyImproved,
                            summary,
                        );
                    }

                    if verified {
                        return build_result(
                            input,
                            DecisionKind::KeepOriginal,
                            EvidenceSufficiency::Sufficient,
                            input.current_frame,
                            usable_options,
                            ReasonCode::AlreadyComfortable,
                            "当前尺寸与位置已处于已核实的舒适区间，保持原样。".to_string(),
                        );
                    }
                    return build_result(
                        input,
                        DecisionKind::KeepOriginal,
                        EvidenceSufficiency::InsufficientVisualOnly,
                        input.current_frame,
                        usable_options,
                        ReasonCode::VisualOnlyWithinUnknown,
                        "展示约束未知，当前未作调整，也不表示已确认这样就好。".to_string(),
                    );
                }

                // 需要调整尺寸：未知约束只给视觉建议，不宣称安全。
                if !verified {
                    return build_result(
                        input,
                        DecisionKind::VisualSuggestionOnly,
                        EvidenceSufficiency::InsufficientVisualOnly,
                        best_rect,
                        usable_options,
                        ReasonCode::VisualOnlyUnknownConstraints,
                        "展示约束未知，仅提供视觉比例参考建议，不作为安全缩放依据。".to_string(),
                    );
                }
                let label_note = best_cand
                    .coupled_label
                    .map_or(String::new(), |l| format!("（匹配“{}”）", l));
                return build_result(
                    input,
                    DecisionKind::AdjustSizeAndPosition,
                    EvidenceSufficiency::Sufficient,
                    best_rect,
                    usable_options,
                    ReasonCode::AdjustedForComfort,
                    format!(
                        "已在已核实可用范围内调整尺寸与位置{}以改善留白与舒适度。",
                        label_note
                    ),
                );
            }

            // 当前尺寸本身不满足硬约束（如过窄、越界或不符合任何耦合组）。
            if !verified {
                // 使用候选池中的最优点作为收敛目标，确保二次评估直接满足幂等性（不再跳变）。
                return build_result(
                    input,
                    DecisionKind::VisualSuggestionOnly,
                    EvidenceSufficiency::InsufficientVisualOnly,
                    best_rect,
                    usable_options,
                    ReasonCode::VisualOnlyUnknownConstraints,
                    "展示约束未知但当前尺寸超出可用边界，仅作收敛到工作区内的视觉建议。"
                        .to_string(),
                );
            }

            let grew = best_cand.size.width > current_size.width
                || best_cand.size.height > current_size.height;
            let label_note = best_cand
                .coupled_label
                .map_or(String::new(), |l| format!("（匹配“{}”）", l));
            let (code, summary) = if grew {
                (
                    ReasonCode::ExpandedForUsability,
                    format!(
                        "当前尺寸不足以满足已核实的最小可用约束，已扩大到可行档位{}并重新居中。",
                        label_note
                    ),
                )
            } else {
                (
                    ReasonCode::AdjustedForComfort,
                    format!(
                        "当前尺寸超出工作区或有效上限，已收回到可行档位{}并重新摆放。",
                        label_note
                    ),
                )
            };
            build_result(
                input,
                DecisionKind::AdjustSizeAndPosition,
                EvidenceSufficiency::Sufficient,
                best_rect,
                usable_options,
                code,
                summary,
            )
        }
    }
}
