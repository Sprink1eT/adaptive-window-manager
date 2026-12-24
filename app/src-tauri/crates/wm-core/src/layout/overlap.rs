//! 单个新窗的离线摆放实验。允许错开重叠，不改变通用多窗求解器的分离约束。

use crate::frame_geometry::{validate, Rect};

/// 全部为可见框物理像素。调用方须已核实两块区域，未知时不要估算或参与摆放。
#[derive(Debug, Clone, Copy)]
pub struct Window {
    /// 桌面绝对坐标。
    pub frame: Rect,
    /// 相对可见框左上角，必须完整露出的可点击标题段。
    pub title: Rect,
    /// 相对可见框左上角，必须完整露出的关注区。
    pub focus: Rect,
}

fn contains(outer: Rect, inner: Rect) -> bool {
    validate(outer).is_ok()
        && validate(inner).is_ok()
        && inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

impl Window {
    fn local_frame(self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            ..self.frame
        }
    }

    fn valid_in(self, work: Rect) -> bool {
        contains(work, self.frame)
            && contains(self.local_frame(), self.title)
            && contains(self.local_frame(), self.focus)
    }
}

/// 新窗左上角落在开区间内部才遮挡，边框相接仍可用。边界可能超出 i32。
struct Forbidden {
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
}

/// 只返回新窗可见框，尺寸不变。原位已经满足时返回原框，输入无效或无解返回 None。
/// 仅考虑同一工作区内这两扇窗，不代表真实桌面上的可见性或操作授权。
pub fn place_new_window(work_area: Rect, existing: Window, incoming: Window) -> Option<Rect> {
    if !existing.valid_in(work_area) || !incoming.valid_in(work_area) {
        return None;
    }

    // 新窗在前时保护主窗的两块区域；切回主窗后也要能看见新窗的两块区域。
    let blocked = [
        (existing.title, incoming.local_frame()),
        (existing.focus, incoming.local_frame()),
        (existing.local_frame(), incoming.title),
        (existing.local_frame(), incoming.focus),
    ]
    .map(|(fixed, moving)| {
        let x = i64::from(existing.frame.x) + i64::from(fixed.x) - i64::from(moving.x);
        let y = i64::from(existing.frame.y) + i64::from(fixed.y) - i64::from(moving.y);
        Forbidden {
            left: x - i64::from(moving.width),
            right: x + i64::from(fixed.width),
            top: y - i64::from(moving.height),
            bottom: y + i64::from(fixed.height),
        }
    });

    let native = incoming.frame;
    let (x0, y0) = (i64::from(native.x), i64::from(native.y));
    let right = work_area.x + work_area.width - native.width;
    let bottom = work_area.y + work_area.height - native.height;
    let x_range = i64::from(work_area.x)..=i64::from(right);
    let y_range = i64::from(work_area.y)..=i64::from(bottom);

    // 原位在工作区内。最短位移的每一轴必在原坐标或禁区边上，
    // 否则沿该轴往回挪一像素就有更近的解。最多检查 9 × 9 个点。
    let xs = std::iter::once(x0).chain(blocked.iter().flat_map(|b| [b.left, b.right]));
    let ys = std::iter::once(y0).chain(blocked.iter().flat_map(|b| [b.top, b.bottom]));
    let (x, y) = xs
        .flat_map(|x| ys.clone().map(move |y| (x, y)))
        .filter(|(x, y)| {
            x_range.contains(x)
                && y_range.contains(y)
                && !blocked
                    .iter()
                    .any(|b| b.left < *x && *x < b.right && b.top < *y && *y < b.bottom)
        })
        .min_by_key(|&(x, y)| {
            let dx = x.abs_diff(x0);
            let dy = y.abs_diff(y0);
            (dx * dx + dy * dy, dy, y, x)
        })?;
    Some(Rect {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        ..native
    })
}
