//! 输入校验、冲突检测与可行候选尺寸生成。
//!
//! 设计原则：
//! - 非法几何/DPI 返回 `ComfortError`；逻辑冲突返回 `PreparedPlan::Conflict`，
//!   绝不伪造多余空间或默默丢弃已知约束。
//! - 有 `coupled_options` 时，只在同一耦合区间内采样，绝不跨组拼凑宽高。

use crate::frame_geometry::validate;
use crate::layout::Size;

use super::{
    size_to_logical, ComfortError, ComfortInput, CoupledSizeOption, DisplayConstraints,
    FlexibleSizeOption, SizeBand,
};

/// 内部候选项，附带是否来自某一组耦合约束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CandidateSize {
    pub size: Size,
    pub coupled_label: Option<&'static str>,
}

/// 校验与候选生成后的内部执行计划。
pub(crate) enum PreparedPlan {
    Conflict {
        reason_summary: String,
    },
    Feasible {
        verified: bool,
        effective_min: Size,
        effective_max: Size,
        /// 已与可行边界求交的舒适区间（用于判断当前是否已处于舒适带）。
        active_preferred_band: Option<SizeBand>,
        /// 已核实的耦合可行框列表（空表示无耦合分组限制）。
        valid_coupled: Vec<CoupledBox>,
        /// 按尺寸去重后的可行候选列表（已排除一切违反约束的项）。
        candidates: Vec<CandidateSize>,
        /// 供输出展示的可用范围档位。
        usable_options: Vec<FlexibleSizeOption>,
    },
}

/// 已经过 `[effective_min, effective_max]` 裁剪的有效耦合区间。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CoupledBox {
    pub min: Size,
    pub max: Size,
    pub label: &'static str,
}

impl CoupledBox {
    pub fn contains(self, size: Size) -> bool {
        size.width >= self.min.width
            && size.width <= self.max.width
            && size.height >= self.min.height
            && size.height <= self.max.height
    }
}

fn size_valid(size: Size) -> bool {
    size.width > 0 && size.height > 0
}

fn size_fits(inner: Size, outer: Size) -> bool {
    inner.width <= outer.width && inner.height <= outer.height
}

fn band_ordered(band: SizeBand) -> bool {
    band.min.width <= band.max.width && band.min.height <= band.max.height
}

fn intersect_band(a: SizeBand, min: Size, max: Size) -> Option<SizeBand> {
    let lo = Size {
        width: a.min.width.max(min.width),
        height: a.min.height.max(min.height),
    };
    let hi = Size {
        width: a.max.width.min(max.width),
        height: a.max.height.min(max.height),
    };
    (lo.width <= hi.width && lo.height <= hi.height).then_some(SizeBand { min: lo, max: hi })
}

fn lerp_i32(min: i32, max: i32, num: i64, den: i64) -> i32 {
    if min >= max {
        return min;
    }
    let span = i64::from(max) - i64::from(min);
    (i64::from(min) + (span * num + den / 2) / den) as i32
}

fn push_unique(list: &mut Vec<CandidateSize>, candidate: CandidateSize) {
    if let Some(existing) = list.iter_mut().find(|item| item.size == candidate.size) {
        if existing.coupled_label.is_none() && candidate.coupled_label.is_some() {
            existing.coupled_label = candidate.coupled_label;
        }
        return;
    }
    list.push(candidate);
}

fn sample_box(
    list: &mut Vec<CandidateSize>,
    min: Size,
    max: Size,
    coupled_label: Option<&'static str>,
) {
    if min.width > max.width || min.height > max.height {
        return;
    }
    // 均匀覆盖区间端点与代表性中间档位，避免单一点或硬编码比例。
    for &(wn, hn) in &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (3, 2), (2, 3)] {
        let size = Size {
            width: lerp_i32(min.width, max.width, wn, 4),
            height: lerp_i32(min.height, max.height, hn, 4),
        };
        push_unique(
            list,
            CandidateSize {
                size,
                coupled_label,
            },
        );
    }
}

fn validate_basic_inputs(input: &ComfortInput) -> Result<Size, ComfortError> {
    validate(input.work_area).map_err(|_| ComfortError::InvalidWorkArea)?;
    validate(input.current_frame).map_err(|_| ComfortError::InvalidCurrentFrame)?;
    if input.dpi == 0 {
        return Err(ComfortError::InvalidDpi);
    }
    if let Some(min) = input.app_min_size {
        if !size_valid(min) {
            return Err(ComfortError::InvalidAppMinSize);
        }
    }
    if let Some(band) = input.preference.target_band {
        if !size_valid(band.min) || !size_valid(band.max) || !band_ordered(band) {
            return Err(ComfortError::InvalidPreferenceGeometry);
        }
    }
    Ok(Size {
        width: input.work_area.width,
        height: input.work_area.height,
    })
}

fn validate_verified_geometry(
    constraints: &super::VerifiedDisplayConstraints,
) -> Result<(), ComfortError> {
    if !size_valid(constraints.min_usable) {
        return Err(ComfortError::InvalidConstraintGeometry);
    }
    if let Some(max_useful) = constraints.max_useful {
        if !size_valid(max_useful) {
            return Err(ComfortError::InvalidConstraintGeometry);
        }
    }
    if let Some(band) = constraints.preferred_band {
        if !size_valid(band.min) || !size_valid(band.max) {
            return Err(ComfortError::InvalidConstraintGeometry);
        }
    }
    for opt in &constraints.coupled_options {
        if !size_valid(opt.min) || !size_valid(opt.max) {
            return Err(ComfortError::InvalidConstraintGeometry);
        }
    }
    Ok(())
}

fn build_usable_options(
    candidates: &[CandidateSize],
    work_area_size: Size,
    dpi: u32,
) -> Vec<FlexibleSizeOption> {
    let mut options: Vec<FlexibleSizeOption> = candidates
        .iter()
        .map(|cand| FlexibleSizeOption {
            size: cand.size,
            logical_size: size_to_logical(cand.size, dpi),
            coupled_label: cand.coupled_label,
            fits_work_area: size_fits(cand.size, work_area_size),
        })
        .collect();
    options.sort_by_key(|opt| {
        (
            opt.coupled_label.unwrap_or(""),
            i64::from(opt.size.width) * i64::from(opt.size.height),
            opt.size.width,
            opt.size.height,
        )
    });
    options
}

fn filter_coupled(
    coupled: &[CoupledSizeOption],
    effective_min: Size,
    effective_max: Size,
) -> Result<Vec<CoupledBox>, String> {
    let mut valid = Vec::new();
    for opt in coupled {
        if opt.min.width > opt.max.width || opt.min.height > opt.max.height {
            return Err(format!("耦合约束组“{}”的最小尺寸大于最大尺寸。", opt.label));
        }
        let lo = Size {
            width: opt.min.width.max(effective_min.width),
            height: opt.min.height.max(effective_min.height),
        };
        let hi = Size {
            width: opt.max.width.min(effective_max.width),
            height: opt.max.height.min(effective_max.height),
        };
        if lo.width <= hi.width && lo.height <= hi.height {
            valid.push(CoupledBox {
                min: lo,
                max: hi,
                label: opt.label,
            });
        }
    }
    if valid.is_empty() {
        return Err("没有任何已核实的耦合尺寸组能同时满足工作区与最小可用约束。".to_string());
    }
    Ok(valid)
}

fn sample_unknown_references(
    list: &mut Vec<CandidateSize>,
    effective_min: Size,
    work_area_size: Size,
) {
    // 展示约束未知时，只生成少量保守的视觉比例参考档位（按工作区占比收敛）。
    for &(wp, hp) in &[(55, 68), (64, 76), (72, 82), (48, 72)] {
        let w = (i64::from(work_area_size.width) * wp / 100) as i32;
        let h = (i64::from(work_area_size.height) * hp / 100) as i32;
        let size = Size {
            width: w.clamp(effective_min.width, work_area_size.width),
            height: h.clamp(effective_min.height, work_area_size.height),
        };
        push_unique(
            list,
            CandidateSize {
                size,
                coupled_label: None,
            },
        );
    }
}

/// 校验输入并生成内部可执行计划。
pub(crate) fn validate_and_prepare(input: &ComfortInput) -> Result<PreparedPlan, ComfortError> {
    let work_area_size = validate_basic_inputs(input)?;

    // 应用最小尺寸若本身已大于工作区，即使展示约束未知也确认为无法安全容纳。
    if let Some(app_min) = input.app_min_size {
        if !size_fits(app_min, work_area_size) {
            return Ok(PreparedPlan::Conflict {
                reason_summary: "应用声明的最小尺寸大于当前工作区，无法在不越界的情况下安全容纳。"
                    .to_string(),
            });
        }
    }

    match &input.display_constraints {
        DisplayConstraints::Unknown => {
            let effective_min = input.app_min_size.unwrap_or(Size {
                width: 1,
                height: 1,
            });
            let mut candidates = Vec::new();
            sample_unknown_references(&mut candidates, effective_min, work_area_size);
            let usable_options = build_usable_options(&candidates, work_area_size, input.dpi);
            Ok(PreparedPlan::Feasible {
                verified: false,
                effective_min,
                effective_max: work_area_size,
                active_preferred_band: None,
                valid_coupled: Vec::new(),
                candidates,
                usable_options,
            })
        }
        DisplayConstraints::Verified(constraints) => {
            validate_verified_geometry(constraints)?;

            if !size_fits(constraints.min_usable, work_area_size) {
                return Ok(PreparedPlan::Conflict {
                    reason_summary:
                        "已核实的最小可用尺寸大于当前工作区，无法在不丢内容或越界的前提下放下。"
                            .to_string(),
                });
            }

            if let Some(max_useful) = constraints.max_useful {
                if constraints.min_usable.width > max_useful.width
                    || constraints.min_usable.height > max_useful.height
                {
                    return Ok(PreparedPlan::Conflict {
                        reason_summary:
                            "已核实的最小可用尺寸大于有效上限，约束自相矛盾，暂不强行调整。"
                                .to_string(),
                    });
                }
            }

            if let Some(band) = constraints.preferred_band {
                if !band_ordered(band) {
                    return Ok(PreparedPlan::Conflict {
                        reason_summary: "舒适区间的最小尺寸大于最大尺寸，约束自相矛盾，暂不调整。"
                            .to_string(),
                    });
                }
            }

            let effective_min = Size {
                width: constraints
                    .min_usable
                    .width
                    .max(input.app_min_size.map_or(1, |m| m.width)),
                height: constraints
                    .min_usable
                    .height
                    .max(input.app_min_size.map_or(1, |m| m.height)),
            };
            let effective_max = Size {
                width: work_area_size
                    .width
                    .min(constraints.max_useful.map_or(i32::MAX, |m| m.width)),
                height: work_area_size
                    .height
                    .min(constraints.max_useful.map_or(i32::MAX, |m| m.height)),
            };

            if effective_min.width > effective_max.width
                || effective_min.height > effective_max.height
            {
                return Ok(PreparedPlan::Conflict {
                    reason_summary:
                        "应用最小尺寸、最小可用尺寸与有效上限/工作区之间没有交集，无法安全容纳。"
                            .to_string(),
                });
            }

            let active_preferred_band = constraints
                .preferred_band
                .and_then(|band| intersect_band(band, effective_min, effective_max));

            let valid_coupled = if constraints.coupled_options.is_empty() {
                Vec::new()
            } else {
                match filter_coupled(&constraints.coupled_options, effective_min, effective_max) {
                    Ok(list) => list,
                    Err(reason_summary) => return Ok(PreparedPlan::Conflict { reason_summary }),
                }
            };

            let mut candidates = Vec::new();
            if !valid_coupled.is_empty() {
                // 只在每个合法耦合框内部采样，绝不交叉组合不同组的宽高。
                for group in &valid_coupled {
                    sample_box(&mut candidates, group.min, group.max, Some(group.label));
                }
            } else if let Some(band) = active_preferred_band {
                sample_box(&mut candidates, band.min, band.max, None);
                // 若舒适区间之外还存在边界档位，保留最小/最大可行点作为备选范围。
                push_unique(
                    &mut candidates,
                    CandidateSize {
                        size: effective_min,
                        coupled_label: None,
                    },
                );
                push_unique(
                    &mut candidates,
                    CandidateSize {
                        size: effective_max,
                        coupled_label: None,
                    },
                );
            } else {
                sample_box(&mut candidates, effective_min, effective_max, None);
            }

            let usable_options = build_usable_options(&candidates, work_area_size, input.dpi);
            Ok(PreparedPlan::Feasible {
                verified: true,
                effective_min,
                effective_max,
                active_preferred_band,
                valid_coupled,
                candidates,
                usable_options,
            })
        }
    }
}
