//! 单窗舒适尺寸与位置评估纯逻辑（#358，ADR 0021）。
//!
//! 职责边界：
//! - 只接受调用者提供的矩形、DPI、应用最小尺寸与展示约束快照，不触碰真实窗口、
//!   不读注册表、不写盘、不包含应用名硬编码。
//! - 严格区分“可用约束已核实”“约束未知仅作视觉参考”“约束冲突无法安全容纳”。
//! - 尺寸与位置分开评分，先尝试保持原样或仅调整位置；满足幂等性，重复计算不漂移。

mod candidates;
mod scoring;
mod trial;

pub use trial::evaluate_window_trial;

use crate::frame_geometry::Rect;
use crate::layout::Size;

/// Windows 标准 100% 缩放对应的基准 DPI。
pub const STANDARD_DPI: u32 = 96;

/// 展示条件约束：未知或已核实。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayConstraints {
    /// 仅有外框或应用最小值，无法证实缩小后各必要窗格仍可读、可操作。
    Unknown,
    /// 调用者已核实的展示条件（所有字段均为物理像素）。
    Verified(VerifiedDisplayConstraints),
}

/// 已核实的展示条件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedDisplayConstraints {
    /// 保证内容正常阅读与操作所需的最小可见宽高。
    pub min_usable: Size,
    /// 继续放大也不再增加有效信息的上限；`None` 表示可占满工作区。
    pub max_useful: Option<Size>,
    /// 已知舒适区间（非硬约束，位于 `[min_usable, max_useful]` 内时优先考虑）。
    pub preferred_band: Option<SizeBand>,
    /// 成对耦合的可用宽高范围（例如不同列布局），绝不跨组拼凑宽高。
    pub coupled_options: Vec<CoupledSizeOption>,
}

/// 连续尺寸区间（物理像素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeBand {
    pub min: Size,
    pub max: Size,
}

/// 一组必须同时满足的宽高范围及其用途说明。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoupledSizeOption {
    pub min: Size,
    pub max: Size,
    pub label: &'static str,
}

/// 用户显式表达的偏好（仅在已核实可用范围内生效，冲突时让位于可用性）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct UserPreference {
    /// 期望的尺寸区间（物理像素）。
    pub target_band: Option<SizeBand>,
    /// 留白与覆盖率倾向。
    pub density_bias: DensityBias,
    /// 已知用途短暂的窗口可优先比较居中；不可仅凭刚打开就置为 true。
    pub prefer_centered_transient: bool,
}

/// 空间松紧倾向。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DensityBias {
    /// 默认：综合取舍，留出适度呼吸空间。
    #[default]
    Adaptive,
    /// 偏紧凑集中。
    Compact,
    /// 偏舒展宽裕。
    Spacious,
}

/// 证据充分程度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceSufficiency {
    /// 展示约束已核实且存在可行方案。
    Sufficient,
    /// 展示约束未知，仅能比较视觉外观，不可宣称缩小安全或“这样就好”。
    InsufficientVisualOnly,
    /// 已知约束自相矛盾或无法放入当前工作区。
    Conflicting,
}

/// 单窗评估决策结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionKind {
    /// 保持原位置与原尺寸（未知约束下不代表已核实舒适）。
    KeepOriginal,
    /// 尺寸已合适，仅移动位置以避开越界或贴边。
    AdjustPositionOnly,
    /// 已核实约束下调整尺寸，必要时一并调整位置。
    AdjustSizeAndPosition,
    /// 展示约束未知，仅给出视觉参考建议，不作为安全缩放依据。
    VisualSuggestionOnly,
    /// 约束冲突或无法在当前工作区内安全容纳。
    CannotFitOrConflict,
}

/// 为未来多窗协作预留的一个可用尺寸选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlexibleSizeOption {
    /// 物理像素宽高。
    pub size: Size,
    /// 折算到 100% 基准 DPI 的逻辑宽高（DIPs）。
    pub logical_size: Size,
    /// 若来自耦合约束组，保留所属组的标签。
    pub coupled_label: Option<&'static str>,
    /// 是否能完整放入当前工作区。
    pub fits_work_area: bool,
}

/// 窗口四边相对工作区边缘的有符号留白（物理像素，负值表示越界，超出 i32 范围时饱和）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkAreaMargins {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 稳定机器可读原因码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonCode {
    AlreadyComfortable,
    NoSignificantGain,
    PositionOnlyImproved,
    ClampedIntoWorkArea,
    ExpandedForUsability,
    AdjustedForComfort,
    VisualOnlyUnknownConstraints,
    VisualOnlyWithinUnknown,
    ConflictingConstraints,
}

impl ReasonCode {
    /// 返回稳定蛇形码，便于测试、界面对照或匿名日志统计。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AlreadyComfortable => "already_comfortable",
            Self::NoSignificantGain => "no_significant_gain",
            Self::PositionOnlyImproved => "position_only_improved",
            Self::ClampedIntoWorkArea => "clamped_into_work_area",
            Self::ExpandedForUsability => "expanded_for_usability",
            Self::AdjustedForComfort => "adjusted_for_comfort",
            Self::VisualOnlyUnknownConstraints => "visual_only_unknown_constraints",
            Self::VisualOnlyWithinUnknown => "visual_only_within_unknown",
            Self::ConflictingConstraints => "conflicting_constraints",
        }
    }
}

/// 非法输入错误（可恢复的逻辑冲突返回 `CannotFitOrConflict` 而非此错误）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComfortError {
    InvalidWorkArea,
    InvalidCurrentFrame,
    InvalidDpi,
    InvalidAppMinSize,
    InvalidConstraintGeometry,
    InvalidPreferenceGeometry,
}

/// 单窗舒适度评估输入（全部矩形与尺寸均为物理像素）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComfortInput {
    pub work_area: Rect,
    pub current_frame: Rect,
    pub dpi: u32,
    pub app_min_size: Option<Size>,
    pub display_constraints: DisplayConstraints,
    pub preference: UserPreference,
}

/// 单窗舒适度评估输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComfortResult {
    pub decision: DecisionKind,
    pub evidence: EvidenceSufficiency,
    pub original_frame: Rect,
    pub recommended_frame: Rect,
    pub original_margins: WorkAreaMargins,
    pub recommended_margins: WorkAreaMargins,
    /// 仅含已核实的可用尺寸档位，展示条件未知或冲突时为空。
    pub usable_options: Vec<FlexibleSizeOption>,
    pub reason_code: ReasonCode,
    /// 面向用户的单句中文原因说明。
    pub reason_summary: String,
}

/// 评估单窗当前尺寸与位置是否舒适，并给出可解释建议与可用范围。
pub fn evaluate_window_comfort(input: &ComfortInput) -> Result<ComfortResult, ComfortError> {
    let plan = candidates::validate_and_prepare(input)?;
    Ok(scoring::evaluate_prepared(input, plan, false))
}

/// 物理像素折算为逻辑 DIPs（四舍五入，正数至少为 1）。
pub(crate) fn px_to_logical(px: i32, dpi: u32) -> i32 {
    if px <= 0 {
        return 0;
    }
    let scaled = (i64::from(px) * i64::from(STANDARD_DPI) + i64::from(dpi) / 2) / i64::from(dpi);
    scaled.clamp(1, i64::from(i32::MAX)) as i32
}

/// 逻辑 DIPs 折算为物理像素（四舍五入，正数至少为 1）。
pub(crate) fn logical_to_px(dip: i32, dpi: u32) -> i32 {
    if dip <= 0 {
        return 0;
    }
    let scaled =
        (i64::from(dip) * i64::from(dpi) + i64::from(STANDARD_DPI) / 2) / i64::from(STANDARD_DPI);
    scaled.clamp(1, i64::from(i32::MAX)) as i32
}

/// 物理 `Size` 折算为逻辑 `Size`。
pub(crate) fn size_to_logical(size: Size, dpi: u32) -> Size {
    Size {
        width: px_to_logical(size.width, dpi),
        height: px_to_logical(size.height, dpi),
    }
}

/// 计算矩形四边相对工作区边缘的有符号留白（负值代表越界像素数）。
pub(crate) fn work_area_margins(frame: Rect, work_area: Rect) -> WorkAreaMargins {
    // 两个合法矩形的边距仍可能超过 i32，算完对边后再缩窄，避免越界符号翻转。
    let left = i64::from(frame.x) - i64::from(work_area.x);
    let top = i64::from(frame.y) - i64::from(work_area.y);
    let margin = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    WorkAreaMargins {
        left: margin(left),
        top: margin(top),
        right: margin(i64::from(work_area.width) - i64::from(frame.width) - left),
        bottom: margin(i64::from(work_area.height) - i64::from(frame.height) - top),
    }
}

/// 判断窗口四边是否完整落在工作区内（贴边允许，超出 1px 即为 false）。
pub(crate) fn frame_inside_work_area(frame: Rect, work_area: Rect) -> bool {
    let m = work_area_margins(frame, work_area);
    m.left >= 0 && m.top >= 0 && m.right >= 0 && m.bottom >= 0
}

#[cfg(test)]
mod limits {
    use super::*;

    #[test]
    fn distant_valid_rectangles_keep_the_sign_of_each_margin() {
        let area = Rect {
            x: i32::MIN,
            y: 1,
            width: 1,
            height: 1,
        };
        let frame = Rect {
            x: 1,
            y: i32::MIN,
            ..area
        };
        assert_eq!(
            work_area_margins(frame, area),
            WorkAreaMargins {
                left: i32::MAX,
                top: i32::MIN,
                right: i32::MIN,
                bottom: i32::MAX,
            }
        );
        let wide = Rect {
            x: i32::MIN,
            y: 1,
            width: i32::MAX,
            height: 1,
        };
        assert!(!frame_inside_work_area(wide, Rect { x: 1, ..area }));
    }

    #[test]
    fn coverage_scores_scale_to_the_largest_valid_work_area() {
        let area = Size {
            width: i32::MAX,
            height: i32::MAX,
        };
        let half = Size {
            height: area.height / 2,
            ..area
        };
        let coverage =
            |size| scoring::visual_scores(size, area, STANDARD_DPI, DensityBias::Adaptive)[3];
        assert_eq!(coverage(half), 260);
        assert_eq!(coverage(area), 42);
    }

    #[test]
    fn positive_dpi_conversions_stop_at_the_largest_size() {
        assert_eq!(px_to_logical(i32::MAX, 1), i32::MAX);
        assert_eq!(logical_to_px(i32::MAX, u32::MAX), i32::MAX);
    }
}
