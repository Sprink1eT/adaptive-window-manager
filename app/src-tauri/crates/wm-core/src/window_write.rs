//! 窗口写入的纯决策：状态表、回读判定与重试上限。
//!
//! 平台调用（还原、设矩形、回读）留在 `wm-win`，本模块只根据已核实的
//! 状态与矩形回答「下一步做什么」，这样决策可以脱离真实窗口单测。

use crate::frame_geometry::Rect;

/// 回读成功容差（物理像素）。
///
/// 取 2px 是吸收 DWM/DPI 取整在整数边距下无法靠重试消除的尾差；
/// 它明显小于最小尺寸夹住常见的几十像素量级，不会把真夹住误判成功。
pub const READBACK_TOLERANCE_PX: i32 = 2;

/// `SetWindowPos` 的总尝试上限：首次设置加一次纠正重设。
///
/// 上限封顶是为了在最小尺寸夹住时不死循环，与旧版「最多重试一次」一致。
pub const MAX_SET_WINDOW_POS_ATTEMPTS: u32 = 2;

/// 写前窗口的显示状态（由 75 快照的 `showCmd` 映射而来）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowState {
    Normal,
    Maximized,
    Minimized,
}

/// 写前决策结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteDecision {
    /// 普通态且可见，直接设矩形。
    Direct,
    /// 最大化/最小化且可见：先还原并重读普通态快照，再设矩形。
    RestoreThenDirect,
    /// 隐藏窗口跳过，不显示、不还原、不设矩形。
    SkipHidden,
}

/// 跳过原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    Hidden,
    /// 窗口被 DWM 隐藏（其它虚拟桌面/后台 UWP）：样式上仍可见，但不在当前桌面。
    Cloaked,
}

/// 依据「显示状态 × 是否可见 × 是否被 DWM 隐藏」做状态决策表判定。
///
/// 隐藏优先于还原：把隐藏的最小化窗口还原会让它突然冒出来，
/// 所以任何显示状态下不可见都先跳过。cloaked 窗口在其它桌面上，
/// 对它还原或设矩形可能触发桌面切换，同样先跳过；它优先于最大化/最小化
/// 的还原，但不优先于不可见（后者更直接）。最大化/最小化必须先还原，
/// 因为此时读到的边框与边距描述的是工作区溢出值，不能用来算外框。
pub fn decide_write(show_state: ShowState, is_visible: bool, is_cloaked: bool) -> WriteDecision {
    if !is_visible || is_cloaked {
        return WriteDecision::SkipHidden;
    }
    match show_state {
        ShowState::Normal => WriteDecision::Direct,
        ShowState::Maximized | ShowState::Minimized => WriteDecision::RestoreThenDirect,
    }
}

/// 回读判定结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadbackVerdict {
    WithinTolerance,
    BeyondTolerance,
}

/// 两矩形四分量差值是否都在容差内（差值用 i64 算，避免 i32 相减溢出）。
pub fn rect_within_tolerance(actual: Rect, target: Rect, tolerance_px: i32) -> bool {
    let delta = rect_delta(actual, target);
    let tolerance = i64::from(tolerance_px).abs();
    delta.dx.abs() <= tolerance
        && delta.dy.abs() <= tolerance
        && delta.dw.abs() <= tolerance
        && delta.dh.abs() <= tolerance
}

/// 按固定容差分类回读结果。
pub fn classify_readback(target: Rect, actual: Rect) -> ReadbackVerdict {
    if rect_within_tolerance(actual, target, READBACK_TOLERANCE_PX) {
        ReadbackVerdict::WithinTolerance
    } else {
        ReadbackVerdict::BeyondTolerance
    }
}

/// 是否还允许用新边距纠正重设一次。
///
/// `attempts_done` 是已经发出的 `SetWindowPos` 次数；首次后为 1，
/// 此时超差才值得用刚回读的新边距重试。命中容差不再写，
/// 达到上限后停下改为部分生效，避免对最小尺寸死循环。
pub fn should_retry(target: Rect, actual: Rect, attempts_done: u32) -> bool {
    attempts_done < MAX_SET_WINDOW_POS_ATTEMPTS
        && classify_readback(target, actual) == ReadbackVerdict::BeyondTolerance
}

/// 实际矩形相对目标的四分量差值（实际 − 目标），单位物理像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectDelta {
    pub dx: i64,
    pub dy: i64,
    pub dw: i64,
    pub dh: i64,
}

/// 计算差值；用 i64 是因为合法 i32 坐标相减可能超出 i32。
pub fn rect_delta(actual: Rect, target: Rect) -> RectDelta {
    RectDelta {
        dx: i64::from(actual.x) - i64::from(target.x),
        dy: i64::from(actual.y) - i64::from(target.y),
        dw: i64::from(actual.width) - i64::from(target.width),
        dh: i64::from(actual.height) - i64::from(target.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn 状态决策表_普通态直接设() {
        assert_eq!(
            decide_write(ShowState::Normal, true, false),
            WriteDecision::Direct
        );
    }

    #[test]
    fn 状态决策表_最大化与最小化先还原() {
        for state in [ShowState::Maximized, ShowState::Minimized] {
            assert_eq!(
                decide_write(state, true, false),
                WriteDecision::RestoreThenDirect
            );
        }
    }

    #[test]
    fn 状态决策表_隐藏优先跳过() {
        for state in [
            ShowState::Normal,
            ShowState::Maximized,
            ShowState::Minimized,
        ] {
            assert_eq!(decide_write(state, false, false), WriteDecision::SkipHidden);
        }
    }

    #[test]
    fn 状态决策表_cloaked优先跳过() {
        for state in [
            ShowState::Normal,
            ShowState::Maximized,
            ShowState::Minimized,
        ] {
            assert_eq!(decide_write(state, true, true), WriteDecision::SkipHidden);
        }
    }

    #[test]
    fn 回读判定_容差边界() {
        let target = rect(100, 100, 800, 600);
        // 四分量恰在 2px 内算成功，3px 超差。
        assert!(rect_within_tolerance(rect(102, 98, 802, 598), target, 2));
        assert!(!rect_within_tolerance(rect(103, 100, 800, 600), target, 2));
        assert!(!rect_within_tolerance(rect(100, 100, 800, 603), target, 2));
        assert_eq!(
            classify_readback(target, rect(101, 101, 801, 601)),
            ReadbackVerdict::WithinTolerance
        );
        assert_eq!(
            classify_readback(target, rect(100, 100, 900, 600)),
            ReadbackVerdict::BeyondTolerance
        );
    }

    #[test]
    fn 回读判定_负坐标多屏差值() {
        let target = rect(-1920, -100, 800, 600);
        assert_eq!(
            classify_readback(target, rect(-1919, -102, 799, 602)),
            ReadbackVerdict::WithinTolerance
        );
    }

    #[test]
    fn 重试判定_超差才在上限内重试() {
        let target = rect(0, 0, 800, 600);
        let beyond = rect(0, 0, 900, 600);
        let within = rect(1, 0, 800, 600);
        assert!(should_retry(target, beyond, 1));
        assert!(!should_retry(target, beyond, MAX_SET_WINDOW_POS_ATTEMPTS));
        assert!(!should_retry(target, within, 1));
    }

    #[test]
    fn 差值_正负号与极值不溢出() {
        assert_eq!(
            rect_delta(rect(90, 120, 900, 500), rect(100, 100, 800, 600)),
            RectDelta {
                dx: -10,
                dy: 20,
                dw: 100,
                dh: -100
            }
        );
        let delta = rect_delta(rect(i32::MIN, 0, 1, 1), rect(i32::MAX, 0, 1, 1));
        assert_eq!(delta.dx, i64::from(i32::MIN) - i64::from(i32::MAX));
    }
}
