//! 面板的鼠标消息和缩放输入。无须创建窗口即可回放。
use std::cell::Cell;

type Hit = (i32, isize);

// 捕获期间会收到负坐标。是否有动效与控件能否悬停无关。
pub(super) fn inside(point: isize, width: i32, height: i32) -> bool {
    let (x, y) = (point as i16 as i32, (point >> 16) as i16 as i32);
    (0..width).contains(&x) && (0..height).contains(&y)
}

// 新控件的移动可能早于旧控件的离开。换行只重画同一列表一次。
pub(super) fn enter(hot: &Cell<Hit>, next: Hit, mut redraw: impl FnMut(i32)) {
    let old = hot.replace(next);
    if old.0 != 0 && old.0 != next.0 {
        redraw(old.0);
    }
    if old != next {
        redraw(next.0);
    }
}

pub(super) fn leave(hot: &Cell<Hit>, id: i32) -> bool {
    if hot.get().0 != id {
        return false;
    }
    hot.set((0, -1));
    true
}

// 切屏消息或已创建窗口的 DPI 优先。仅首次定位或无法读取时再查对应屏幕。
pub(super) fn dpi(
    window: Option<u32>,
    monitor: impl FnOnce() -> Option<(u32, u32)>,
    system: impl FnOnce() -> u32,
) -> u32 {
    window
        .filter(|&d| d > 0)
        .or_else(|| {
            monitor()
                .filter(|(x, y)| x == y && (96..=768).contains(x))
                .map(|v| v.0)
        })
        .unwrap_or_else(|| system().max(96))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_leave_cannot_erase_the_next_hover() {
        let hot = Cell::new((203, 0));
        let mut dirty = Vec::new();
        enter(&hot, (207, 0), |id| dirty.push(id));
        assert_eq!(dirty, [203, 207]);
        assert!(!leave(&hot, 203));
        assert_eq!(hot.get(), (207, 0));
        enter(&hot, (201, 1), |id| dirty.push(id));
        dirty.clear();
        for row in [2, 2, 2] {
            enter(&hot, (201, row), |id| dirty.push(id));
        }
        assert_eq!(dirty, [201]);
        assert!(leave(&hot, 201));
        assert!(!leave(&hot, 201));
    }

    #[test]
    fn captured_coordinates_are_signed_and_exclude_right_and_bottom() {
        let point = |x: i16, y: i16| ((y as isize) << 16) | x as u16 as isize;
        assert!(inside(point(0, 0), 100, 28));
        assert!(inside(point(99, 27), 100, 28));
        for p in [point(-1, 0), point(1, -1), point(100, 0), point(0, 28)] {
            assert!(!inside(p, 100, 28));
        }
        assert!(!inside(0, 0, 28));
    }

    #[test]
    fn startup_uses_the_selected_monitor_but_a_switch_uses_the_window() {
        assert_eq!(dpi(None, || Some((144, 144)), || 96), 144);
        assert_eq!(dpi(Some(168), || panic!(), || panic!()), 168);
        assert_eq!(dpi(Some(0), || Some((120, 120)), || panic!()), 120);
        for failed in [None, Some((144, 120)), Some((0, 0)), Some((769, 769))] {
            assert_eq!(dpi(None, || failed, || 120), 120);
        }
        assert_eq!(dpi(None, || None, || 0), 96);
    }
}
