//! 基础手调偏好实验：两次独立、可比的完成事件才给出弱偏好。
//!
//! 调用者负责把手调前后的可见框转换成整数逻辑单位，并核实事件归属。
//! 本模块只判断一对观察；不保留事件、偏好或任何运行时状态。

use crate::auto_fit_policy::{
    AdjustPermission, DisplayState, ElevationState, GateSnapshot, GeometrySource, IdentityState,
    InteractionState, PrivacyState, WindowValidity,
};

/// 相对于工作区左上角的矩形，全部字段使用整数逻辑单位（96 DPI）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 可比上下文：只在同一工作区标识、尺寸和 DPI 下比较。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkContext {
    /// 调用方核实的不透明工作区标识，零表示不可核实。
    pub work_area_id: u64,
    pub logical_width: i32,
    pub logical_height: i32,
    pub dpi: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometrySample {
    pub context: WorkContext,
    pub rect: LogicalRect,
    pub display_state: DisplayState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustmentKind {
    Move,
    Resize,
}

/// 一次完整的明确手调；同一次操作的重复通知必须使用相同的 operation_id。
/// operation_id 在两次比较的观察之间须唯一标识真正独立的操作（零为无效）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adjustment {
    pub operation_id: u64,
    pub gate: GateSnapshot,
    pub source: GeometrySource,
    pub kind: AdjustmentKind,
    pub before: GeometrySample,
    pub after: GeometrySample,
}

/// 实验参数，分别表示每个尺寸分量与每个位置分量允许的最大绝对差。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreferenceTolerance {
    pub size: u32,
    pub position: u32,
}

/// 两次手调确认的弱偏好，使用第二次真实观察的对应分量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeakPreference {
    Size { width: i32, height: i32 },
    Position { x: i32, y: i32 },
}

fn valid_sample(sample: GeometrySample) -> bool {
    let rect = sample.rect;
    let context = sample.context;
    sample.display_state == DisplayState::Normal
        && context.work_area_id != 0
        // 与 monitor_geometry 的 DPI 合理范围一致。
        && (48..=960).contains(&context.dpi)
        && rect.width > 0
        && rect.height > 0
        && rect.x >= 0
        && rect.y >= 0
        && i64::from(rect.x) + i64::from(rect.width) <= i64::from(context.logical_width)
        && i64::from(rect.y) + i64::from(rect.height) <= i64::from(context.logical_height)
}

fn eligible(adjustment: Adjustment) -> bool {
    let gate = adjustment.gate;
    adjustment.operation_id != 0
        && adjustment.source == GeometrySource::ManualCompleted
        && gate.identity == IdentityState::Verified
        && gate.validity == WindowValidity::Valid
        && gate.privacy == PrivacyState::NotPrivate
        && gate.elevation == ElevationState::NotElevated
        && gate.permission == AdjustPermission::Allowed
        && gate.interaction == InteractionState::Idle
        && adjustment.before.context == adjustment.after.context
        && valid_sample(adjustment.before)
        && valid_sample(adjustment.after)
}

fn preference_component(adjustment: Adjustment) -> Option<WeakPreference> {
    let before = adjustment.before.rect;
    let after = adjustment.after.rect;
    let resized = before.width != after.width || before.height != after.height;
    let moved = before.x != after.x || before.y != after.y;
    match adjustment.kind {
        AdjustmentKind::Move if moved && !resized => Some(WeakPreference::Position {
            x: after.x,
            y: after.y,
        }),
        // 左边或上边缩放也会改变原点，但没有独立的移动证据。
        AdjustmentKind::Resize if resized => Some(WeakPreference::Size {
            width: after.width,
            height: after.height,
        }),
        _ => None,
    }
}

/// 输入按操作先后排列。任何未知态、重复、不同应用或上下文均不产生偏好。
/// 仅比较两个操作均明确调整过的同类分量，边界值（等于容差）通过。
pub fn infer_weak_preference(
    first: Adjustment,
    second: Adjustment,
    tolerance: PreferenceTolerance,
) -> Option<WeakPreference> {
    if !eligible(first)
        || !eligible(second)
        || first.operation_id == second.operation_id
        || first.gate.app_id != second.gate.app_id
        || first.after.context != second.after.context
    {
        return None;
    }

    let earlier = preference_component(first)?;
    let later = preference_component(second)?;
    match (earlier, later) {
        (
            WeakPreference::Size {
                width: w1,
                height: h1,
            },
            WeakPreference::Size {
                width: w2,
                height: h2,
            },
        ) if w1.abs_diff(w2) <= tolerance.size && h1.abs_diff(h2) <= tolerance.size => Some(later),
        (WeakPreference::Position { x: x1, y: y1 }, WeakPreference::Position { x: x2, y: y2 })
            if x1.abs_diff(x2) <= tolerance.position && y1.abs_diff(y2) <= tolerance.position =>
        {
            Some(later)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto_fit_policy::{AppId, WindowId};

    const TOLERANCE: PreferenceTolerance = PreferenceTolerance {
        size: 12,
        position: 8,
    };

    fn context() -> WorkContext {
        WorkContext {
            work_area_id: 1,
            logical_width: 1600,
            logical_height: 900,
            dpi: 120,
        }
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> LogicalRect {
        LogicalRect {
            x,
            y,
            width,
            height,
        }
    }

    fn observation(
        operation_id: u64,
        kind: AdjustmentKind,
        before: LogicalRect,
        after: LogicalRect,
    ) -> Adjustment {
        let sample = |rect| GeometrySample {
            context: context(),
            rect,
            display_state: DisplayState::Normal,
        };
        Adjustment {
            operation_id,
            gate: GateSnapshot {
                app_id: AppId::new(1).unwrap(),
                window_id: WindowId::new(1).unwrap(),
                window_generation: 1,
                identity: IdentityState::Verified,
                validity: WindowValidity::Valid,
                privacy: PrivacyState::NotPrivate,
                elevation: ElevationState::NotElevated,
                permission: AdjustPermission::Allowed,
                interaction: InteractionState::Idle,
            },
            source: GeometrySource::ManualCompleted,
            kind,
            before: sample(before),
            after: sample(after),
        }
    }

    fn resize(id: u64, width: i32, height: i32) -> Adjustment {
        // 从不同边缩放，尺寸改变时原点可能随之改变。
        observation(
            id,
            AdjustmentKind::Resize,
            rect(160, 100, 400, 300),
            rect(100, 80, width, height),
        )
    }

    fn move_to(id: u64, x: i32, y: i32, width: i32) -> Adjustment {
        observation(
            id,
            AdjustmentKind::Move,
            rect(50, 40, width, 400),
            rect(x, y, width, 400),
        )
    }

    #[test]
    fn resize_uses_only_size_inclusive_tolerance_each_axis() {
        let first = resize(1, 800, 500);
        let mut second = resize(2, 812, 488);
        second.after.rect.x = 400;
        assert_eq!(
            infer_weak_preference(first, second, TOLERANCE),
            Some(WeakPreference::Size {
                width: 812,
                height: 488
            })
        );
        for later in [resize(2, 813, 500), resize(2, 800, 487)] {
            assert_eq!(infer_weak_preference(first, later, TOLERANCE), None);
        }
    }

    #[test]
    fn move_uses_only_position_even_if_sizes_differ_across_operations() {
        let first = move_to(1, 240, 300, 500);
        let second = move_to(2, 232, 308, 900);
        assert_eq!(
            infer_weak_preference(first, second, TOLERANCE),
            Some(WeakPreference::Position { x: 232, y: 308 })
        );
        for later in [move_to(2, 231, 300, 500), move_to(2, 240, 309, 500)] {
            assert_eq!(infer_weak_preference(first, later, TOLERANCE), None);
        }
    }

    #[test]
    fn mixed_kinds_same_result_noop_or_mislabeled_move_cannot_supply_two_samples() {
        let first = move_to(1, 100, 80, 800);
        let mut no_change = move_to(2, 100, 80, 800);
        no_change.before = no_change.after;
        let mut mislabeled = move_to(2, 100, 80, 800);
        mislabeled.before.rect.width = 799;
        for second in [resize(2, 800, 400), no_change, mislabeled] {
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
        }
        let mut resize_without_size_change = resize(2, 800, 500);
        resize_without_size_change.before.rect.width = 800;
        resize_without_size_change.before.rect.height = 500;
        assert_eq!(
            infer_weak_preference(resize(1, 800, 500), resize_without_size_change, TOLERANCE),
            None
        );
    }

    #[test]
    fn duplicate_event_and_zero_id_rejected_even_if_geometry_matches() {
        let first = resize(1, 800, 500);
        assert_eq!(infer_weak_preference(first, first, TOLERANCE), None);
        assert_eq!(
            infer_weak_preference(first, resize(1, 801, 500), TOLERANCE),
            None
        );
        assert_eq!(
            infer_weak_preference(first, resize(0, 800, 500), TOLERANCE),
            None
        );
        assert!(infer_weak_preference(first, resize(2, 800, 500), TOLERANCE).is_some());
    }

    #[test]
    fn isolates_app_and_context_but_allows_separate_windows_of_same_app() {
        let first = resize(1, 800, 500);
        let mut second = resize(2, 800, 500);
        second.gate.window_id = WindowId::new(2).unwrap();
        assert!(infer_weak_preference(first, second, TOLERANCE).is_some());
        second.gate.app_id = AppId::new(2).unwrap();
        assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);

        for other_context in [
            WorkContext {
                work_area_id: 2,
                ..context()
            },
            WorkContext {
                logical_width: 1601,
                ..context()
            },
            WorkContext {
                logical_height: 901,
                ..context()
            },
            WorkContext {
                dpi: 144,
                ..context()
            },
        ] {
            second = resize(2, 800, 500);
            second.before.context = other_context;
            second.after.context = other_context;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
            second.before.context = context();
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
        }
    }

    #[test]
    fn automatic_undo_incomplete_and_unknown_observations_are_rejected_in_either_slot() {
        let first = resize(1, 800, 500);
        let mut second = resize(2, 800, 500);
        for source in [
            GeometrySource::AutoFit,
            GeometrySource::UndoRestore,
            GeometrySource::ManualInProgress,
            GeometrySource::Programmatic,
            GeometrySource::Unknown,
        ] {
            second.source = source;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
            assert_eq!(infer_weak_preference(second, first, TOLERANCE), None);
        }
    }

    #[test]
    fn invalid_rectangles_and_contexts_fail_closed() {
        let first = resize(1, 800, 500);
        for invalid in [
            rect(-1, 80, 800, 500),
            rect(100, -1, 800, 500),
            rect(100, 80, 0, 500),
            rect(100, 80, 800, -1),
            rect(801, 80, 800, 500),
            rect(100, 401, 800, 500),
            rect(i32::MAX, 80, 800, 500),
            rect(100, 80, i32::MAX, 500),
        ] {
            let mut second = resize(2, 800, 500);
            second.after.rect = invalid;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
            second.after.rect = first.after.rect;
            second.before.rect = invalid;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
        }
        for invalid in [
            WorkContext {
                work_area_id: 0,
                ..context()
            },
            WorkContext {
                logical_width: 0,
                ..context()
            },
            WorkContext {
                logical_height: -1,
                ..context()
            },
            WorkContext {
                dpi: 47,
                ..context()
            },
            WorkContext {
                dpi: 961,
                ..context()
            },
        ] {
            let mut one = first;
            let mut two = resize(2, 800, 500);
            for observation in [&mut one, &mut two] {
                observation.before.context = invalid;
                observation.after.context = invalid;
            }
            assert_eq!(infer_weak_preference(one, two, TOLERANCE), None);
        }
    }

    #[test]
    fn window_state_and_gate_must_be_verified() {
        let first = resize(1, 800, 500);
        for state in [
            DisplayState::Unknown,
            DisplayState::Maximized,
            DisplayState::Minimized,
        ] {
            let mut second = resize(2, 800, 500);
            second.before.display_state = state;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
            second.before.display_state = DisplayState::Normal;
            second.after.display_state = state;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
        }

        let mut second = resize(2, 800, 500);
        let valid_gate = second.gate;
        for gate in [
            GateSnapshot {
                identity: IdentityState::Unknown,
                ..valid_gate
            },
            GateSnapshot {
                validity: WindowValidity::Invalid,
                ..valid_gate
            },
            GateSnapshot {
                privacy: PrivacyState::Private,
                ..valid_gate
            },
            GateSnapshot {
                elevation: ElevationState::Unknown,
                ..valid_gate
            },
            GateSnapshot {
                permission: AdjustPermission::Denied,
                ..valid_gate
            },
            GateSnapshot {
                interaction: InteractionState::Dragging,
                ..valid_gate
            },
        ] {
            second.gate = gate;
            assert_eq!(infer_weak_preference(first, second, TOLERANCE), None);
        }
    }

    #[test]
    fn exact_tolerance_and_work_area_edges_are_valid() {
        let first = move_to(1, 700, 500, 900);
        let second = move_to(2, 700, 500, 900);
        let tolerance = PreferenceTolerance {
            size: 0,
            position: 0,
        };
        assert_eq!(
            infer_weak_preference(first, second, tolerance),
            Some(WeakPreference::Position { x: 700, y: 500 })
        );
        assert_eq!(
            infer_weak_preference(first, move_to(2, 699, 500, 900), tolerance),
            None
        );
    }
}
