//! 新窗离线摆放前的区域证据门控。
//! 只有在两扇窗的标题段与关注区都已核实且当前有效时，才复用 `overlap::place_new_window`；
//! 面对缺失、未核实候选、匿名多候选或已失效快照时拒绝猜测，避免误判用户关注意图。

use crate::frame_geometry::{validate, Rect};
use crate::layout::overlap::{place_new_window, Window};

/// 参与本次摆放判断的窗口角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRole {
    Existing,
    Incoming,
}

/// 窗口内必须完整露出的关键区域类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    Title,
    Focus,
}

/// 单扇窗口整体证据的新鲜度状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceStatus {
    /// 证据对应当前窗口状态，可继续核验各区域。
    Current,
    /// 证据已过期或失效（如窗口已变化），不得继续采信。
    Invalidated,
}

/// 单个关键区域的证据等级；显式区分“已核实”和“仅有线索/缺失/失效”。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionEvidence<'a> {
    /// 缺少该区域的任何记录。
    Missing,
    /// 仅有未经核实的候选或容器线索，绝不按顺序或位置从中猜测。
    UnverifiedCandidates(&'a [Rect]),
    /// 该区域的证据已失效。
    Invalidated,
    /// 已核实的区域，坐标相对所属窗口可见框左上角。
    Verified(Rect),
}

/// 单扇窗口提交给离线摆放门控的几何与区域证据。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowEvidence<'a> {
    /// 桌面绝对坐标（可见框物理像素）。
    pub frame: Rect,
    /// 整窗证据是否仍然有效。
    pub status: EvidenceStatus,
    /// 标题段证据。
    pub title: RegionEvidence<'a>,
    /// 关注区证据。
    pub focus: RegionEvidence<'a>,
}

impl<'a> WindowEvidence<'a> {
    /// 构造标题段和关注区均已核实且当前有效的窗口证据。
    pub const fn verified(frame: Rect, title: Rect, focus: Rect) -> Self {
        Self {
            frame,
            status: EvidenceStatus::Current,
            title: RegionEvidence::Verified(title),
            focus: RegionEvidence::Verified(focus),
        }
    }
}

/// 证据不足的具体原因，用于向调用方说明为何拒绝给出摆放建议。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceGap {
    /// 整窗证据已失效。
    WindowInvalidated,
    /// 缺少该区域证据，或候选切片为空。
    MissingRegion(RegionKind),
    /// 仅存在单一未核实容器/候选，不能直接推定为真实标题段或关注区。
    UnverifiedContainerOnly(RegionKind),
    /// 存在多个无明确依据的匿名候选，拒绝按输入顺序选边。
    AmbiguousCandidates(RegionKind),
    /// 该区域的证据已失效。
    InvalidatedRegion(RegionKind),
}

/// 输入几何或已核实区域本身的非法原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidInputReason {
    /// 工作区尺寸无效或边界相加溢出 `i32`。
    InvalidWorkArea,
    /// 窗口可见框尺寸无效、边界溢出或超出工作区。
    InvalidWindowFrame(WindowRole),
    /// 声明为已核实的区域尺寸无效、边界溢出或超出本窗可见框。
    InvalidVerifiedRegion {
        window: WindowRole,
        region: RegionKind,
    },
}

/// 新窗离线摆放门控的完整判断结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementDecision {
    /// 两边区域均已核实，且新窗当前位置已经互不遮挡，无需移动。
    AlreadyFits,
    /// 两边区域均已核实，建议把新窗平移至该目标可见框（宽高不变，不改已有窗口）。
    MoveTo(Rect),
    /// 两边区域均已核实且输入合法，但工作区内无法在不缩窗的前提下同时保护两扇窗。
    NoSafePlacement,
    /// 任一侧区域证据缺失、仅为未核实候选或已失效；不返回移动目标，也不提示原位已合适。
    InsufficientEvidence {
        window: WindowRole,
        gap: EvidenceGap,
    },
    /// 工作区、窗口可见框或已核实区域存在非法尺寸、越界或整数溢出。
    InvalidInput(InvalidInputReason),
}

fn contains(outer: Rect, inner: Rect) -> bool {
    if validate(outer).is_err() || validate(inner).is_err() {
        return false;
    }
    // 统一提升到 i64 比较右/下边界，防止接近极值时意外溢出。
    let outer_right = i64::from(outer.x) + i64::from(outer.width);
    let outer_bottom = i64::from(outer.y) + i64::from(outer.height);
    let inner_right = i64::from(inner.x) + i64::from(inner.width);
    let inner_bottom = i64::from(inner.y) + i64::from(inner.height);
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner_right <= outer_right
        && inner_bottom <= outer_bottom
}

fn local_frame(frame: Rect) -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
    }
}

fn validate_verified_regions(
    role: WindowRole,
    window: WindowEvidence<'_>,
) -> Result<(), InvalidInputReason> {
    // 仅校验证明为当前有效的已核实矩形；已失效快照和未核实候选绝不被采信或依赖其内容。
    if window.status != EvidenceStatus::Current {
        return Ok(());
    }
    let local = local_frame(window.frame);
    for (kind, evidence) in [
        (RegionKind::Title, window.title),
        (RegionKind::Focus, window.focus),
    ] {
        if let RegionEvidence::Verified(rect) = evidence {
            if !contains(local, rect) {
                return Err(InvalidInputReason::InvalidVerifiedRegion {
                    window: role,
                    region: kind,
                });
            }
        }
    }
    Ok(())
}

fn resolve_region(kind: RegionKind, evidence: RegionEvidence<'_>) -> Result<Rect, EvidenceGap> {
    match evidence {
        RegionEvidence::Verified(rect) => Ok(rect),
        RegionEvidence::Missing => Err(EvidenceGap::MissingRegion(kind)),
        RegionEvidence::Invalidated => Err(EvidenceGap::InvalidatedRegion(kind)),
        // 仅依据候选数量分类，完全不读取候选坐标或顺序，确保匿名多候选对输入顺序严格不变。
        RegionEvidence::UnverifiedCandidates(candidates) => match candidates.len() {
            0 => Err(EvidenceGap::MissingRegion(kind)),
            1 => Err(EvidenceGap::UnverifiedContainerOnly(kind)),
            _ => Err(EvidenceGap::AmbiguousCandidates(kind)),
        },
    }
}

fn resolve_window(
    role: WindowRole,
    window: WindowEvidence<'_>,
) -> Result<Window, (WindowRole, EvidenceGap)> {
    if window.status == EvidenceStatus::Invalidated {
        return Err((role, EvidenceGap::WindowInvalidated));
    }
    let title = resolve_region(RegionKind::Title, window.title).map_err(|gap| (role, gap))?;
    let focus = resolve_region(RegionKind::Focus, window.focus).map_err(|gap| (role, gap))?;
    Ok(Window {
        frame: window.frame,
        title,
        focus,
    })
}

/// 离线判断是否应为新窗给出平移建议。
///
/// 仅在工作区、窗口框与两扇窗的标题段/关注区均合法且已核实有效时，才委托给
/// `overlap::place_new_window`。绝不虚构缺失矩形，绝不按顺序挑选匿名候选，也不修改已有窗口。
pub fn decide_new_window_placement(
    work_area: Rect,
    existing: WindowEvidence<'_>,
    incoming: WindowEvidence<'_>,
) -> PlacementDecision {
    if validate(work_area).is_err() {
        return PlacementDecision::InvalidInput(InvalidInputReason::InvalidWorkArea);
    }
    if !contains(work_area, existing.frame) {
        return PlacementDecision::InvalidInput(InvalidInputReason::InvalidWindowFrame(
            WindowRole::Existing,
        ));
    }
    if !contains(work_area, incoming.frame) {
        return PlacementDecision::InvalidInput(InvalidInputReason::InvalidWindowFrame(
            WindowRole::Incoming,
        ));
    }
    if let Err(reason) = validate_verified_regions(WindowRole::Existing, existing) {
        return PlacementDecision::InvalidInput(reason);
    }
    if let Err(reason) = validate_verified_regions(WindowRole::Incoming, incoming) {
        return PlacementDecision::InvalidInput(reason);
    }

    let existing_window = match resolve_window(WindowRole::Existing, existing) {
        Ok(window) => window,
        Err((window, gap)) => return PlacementDecision::InsufficientEvidence { window, gap },
    };
    let incoming_window = match resolve_window(WindowRole::Incoming, incoming) {
        Ok(window) => window,
        Err((window, gap)) => return PlacementDecision::InsufficientEvidence { window, gap },
    };

    match place_new_window(work_area, existing_window, incoming_window) {
        Some(target) if target == incoming.frame => PlacementDecision::AlreadyFits,
        Some(target) => PlacementDecision::MoveTo(target),
        None => PlacementDecision::NoSafePlacement,
    }
}
