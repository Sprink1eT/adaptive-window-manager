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

/// 演示居中目标的宽高比例分子（3/4 = 工作区 75%）。
pub const DEMO_FIT_RATIO_NUM: u32 = 3;

/// 演示居中目标的宽高比例分母（3/4 = 工作区 75%）。
pub const DEMO_FIT_RATIO_DEN: u32 = 4;

/// 计算工作区内居中、宽高各为工作区 `ratio_num / ratio_den` 的矩形。
///
/// 非法工作区（宽或高非正、终点溢出 `i32`）、非法比例（分子为 0、
/// 分母为 0 或分子大于分母）或截断后尺寸非正时返回 `None`。
/// 目标严格落在工作区内部，左右/上下边距差至多 1px；全部用 `i64`
/// 运算，避免 `i32` 的 `x + width` 与乘法溢出。
pub fn centered_work_area_rect(work_area: Rect, ratio_num: u32, ratio_den: u32) -> Option<Rect> {
    if ratio_num == 0 || ratio_den == 0 || ratio_num > ratio_den {
        return None;
    }
    if work_area.width <= 0 || work_area.height <= 0 {
        return None;
    }
    let right = i64::from(work_area.x) + i64::from(work_area.width);
    let bottom = i64::from(work_area.y) + i64::from(work_area.height);
    i32::try_from(right).ok()?;
    i32::try_from(bottom).ok()?;
    let target_w =
        i64::from(work_area.width).checked_mul(i64::from(ratio_num))? / i64::from(ratio_den);
    let target_h =
        i64::from(work_area.height).checked_mul(i64::from(ratio_num))? / i64::from(ratio_den);
    if target_w <= 0 || target_h <= 0 {
        return None;
    }
    let offset_x = (i64::from(work_area.width) - target_w) / 2;
    let offset_y = (i64::from(work_area.height) - target_h) / 2;
    // 整数除法至多让一侧边距多 1px；超出即几何不自洽，拒绝而非硬塞。
    let slack_x = i64::from(work_area.width) - target_w;
    let slack_y = i64::from(work_area.height) - target_h;
    if (slack_x - 2 * offset_x).abs() > 1 || (slack_y - 2 * offset_y).abs() > 1 {
        return None;
    }
    let new_x = i64::from(work_area.x) + offset_x;
    let new_y = i64::from(work_area.y) + offset_y;
    Some(Rect {
        x: i32::try_from(new_x).ok()?,
        y: i32::try_from(new_y).ok()?,
        width: i32::try_from(target_w).ok()?,
        height: i32::try_from(target_h).ok()?,
    })
}

/// 便捷入口：工作区居中 75% 目标矩形（`3 / 4`）。
pub fn demo_fit_target_rect(work_area: Rect) -> Option<Rect> {
    centered_work_area_rect(work_area, DEMO_FIT_RATIO_NUM, DEMO_FIT_RATIO_DEN)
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

    fn assert_centered_inside(work_area: Rect, got: Rect) {
        assert!(got.width > 0 && got.height > 0);
        assert!(got.x >= work_area.x && got.y >= work_area.y);
        let work_right = i64::from(work_area.x) + i64::from(work_area.width);
        let work_bottom = i64::from(work_area.y) + i64::from(work_area.height);
        assert!(i64::from(got.x) + i64::from(got.width) <= work_right);
        assert!(i64::from(got.y) + i64::from(got.height) <= work_bottom);
        let left = i64::from(got.x) - i64::from(work_area.x);
        let right = work_right - (i64::from(got.x) + i64::from(got.width));
        let top = i64::from(got.y) - i64::from(work_area.y);
        let bottom = work_bottom - (i64::from(got.y) + i64::from(got.height));
        assert!((left - right).abs() <= 1, "左右边距 {left} vs {right}");
        assert!((top - bottom).abs() <= 1, "上下边距 {top} vs {bottom}");
    }

    #[test]
    fn 居中75_1080p与2k含任务栏() {
        let p1080 = rect(0, 0, 1920, 1080);
        let got = demo_fit_target_rect(p1080).unwrap();
        assert_eq!(got, rect(240, 135, 1440, 810));
        assert_centered_inside(p1080, got);
        // 2K 屏去掉 48px 任务栏后的工作区。
        let work2k = rect(0, 0, 2560, 1440 - 48);
        let got2k = demo_fit_target_rect(work2k).unwrap();
        assert_eq!(got2k, rect(320, 174, 1920, 1044));
        assert_centered_inside(work2k, got2k);
        assert_eq!((DEMO_FIT_RATIO_NUM, DEMO_FIT_RATIO_DEN), (3, 4));
        assert_eq!(
            demo_fit_target_rect(p1080),
            centered_work_area_rect(p1080, 3, 4)
        );
    }

    #[test]
    fn 居中75_负坐标副屏与奇数宽高() {
        let negative = rect(-1920, -200, 1920, 1080);
        let got = demo_fit_target_rect(negative).unwrap();
        assert_eq!(got, rect(-1680, -65, 1440, 810));
        assert_centered_inside(negative, got);
        // 奇数宽高且余量为奇数时，靠零一像素边距吸收取整差。
        let odd = rect(-5, 7, 1001, 601);
        let got_odd = demo_fit_target_rect(odd).unwrap();
        assert_eq!(got_odd, rect(120, 82, 750, 450));
        assert_centered_inside(odd, got_odd);
    }

    #[test]
    fn 居中比例_满额与一半() {
        let work_area = rect(10, 20, 800, 600);
        assert_eq!(centered_work_area_rect(work_area, 1, 1), Some(work_area));
        assert_eq!(
            centered_work_area_rect(work_area, 1, 2),
            Some(rect(210, 170, 400, 300))
        );
    }

    #[test]
    fn 居中75_拒绝非法比例与极小工作区() {
        let work_area = rect(0, 0, 1920, 1080);
        assert_eq!(centered_work_area_rect(work_area, 0, 4), None);
        assert_eq!(centered_work_area_rect(work_area, 5, 4), None);
        assert_eq!(centered_work_area_rect(work_area, 3, 0), None);
        // 1×1 按 3/4 截断为 0 尺寸，无合法目标。
        assert_eq!(demo_fit_target_rect(rect(0, 0, 1, 1)), None);
        assert_eq!(demo_fit_target_rect(rect(0, 0, 1, 100)), None);
        assert_eq!(demo_fit_target_rect(rect(0, 0, 100, 1)), None);
        assert_eq!(demo_fit_target_rect(rect(0, 0, 0, 100)), None);
        assert_eq!(demo_fit_target_rect(rect(0, 0, 100, -1)), None);
    }

    #[test]
    fn 居中75_拒绝i32终点溢出() {
        assert_eq!(demo_fit_target_rect(rect(1, 0, i32::MAX, 10)), None);
        assert_eq!(demo_fit_target_rect(rect(0, i32::MAX - 5, 10, 10)), None);
        // 终点恰在 i32::MAX 内仍可计算。
        let edge = rect(i32::MAX - 1920, 0, 1920, 1080);
        let got = demo_fit_target_rect(edge).unwrap();
        assert_centered_inside(edge, got);
    }
}
