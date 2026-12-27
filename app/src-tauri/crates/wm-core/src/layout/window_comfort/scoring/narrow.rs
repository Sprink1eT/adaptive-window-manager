//! 当所有参考都太宽、分数被压低时，另看极窄窗口是否还有补宽空间。

use super::{
    choose_position, ideal_position, logical_to_px, score_size, work_area_margins, CandidateSize,
    ComfortInput, Rect, Size, EDGE_CRAMP_DIPS, MAX_HEIGHT_DIP, MAX_RATIO_MILLI, MAX_WIDTH_DIP,
    MIN_SIZE_GAIN, MIN_WIDTH_DIP,
};

// 最小阅读宽度只作下限。最窄参考按工作区高度的 72% 计算，先去掉
// 超过有效比例或宽度上限的部分。前一半允许全量补宽，再用四分之一渐退。
// 如此一来，参考本身越宽，过渡也越长，不会压到阅读宽度内的最后几像素。
fn progress(input: &ComfortInput, width: i32, references: &[CandidateSize]) -> Option<(i64, i64)> {
    let area = input.work_area;
    if references
        .iter()
        .any(|r| i64::from(r.size.width) * 1000 <= i64::from(r.size.height) * MAX_RATIO_MILLI)
    {
        return None;
    }
    let minimum = logical_to_px(MIN_WIDTH_DIP, input.dpi).min(area.width / 4);
    let height = i64::from(area.height) * 72 / 100;
    let usable =
        (height * MAX_RATIO_MILLI / 1000).min(i64::from(logical_to_px(MAX_WIDTH_DIP, input.dpi)));
    let length = (usable * 3 / 4).max(i64::from(minimum));
    let gap = length - i64::from(width);
    (gap > 0).then_some(((3 * gap).min(length), length))
}

// 两条路径共用同一段进度。补宽时保住已有高度，达到原放大门槛时也不突然缩矮。
pub(super) fn retain_height(
    input: &ComfortInput,
    start: Size,
    goal: Rect,
    references: &[CandidateSize],
) -> Rect {
    if start.height <= goal.height || start.width >= goal.width {
        return goal;
    }
    let Some((step, length)) = progress(input, start.width, references) else {
        return goal;
    };
    let height = goal.height + (i64::from(start.height - goal.height) * step / length) as i32;
    ideal_position(
        Size {
            width: goal.width,
            height,
        },
        input.work_area,
        input.preference,
    )
}

pub(super) fn widen(
    input: &ComfortInput,
    origin: Rect,
    references: &[CandidateSize],
    target: Size,
    target_score: i32,
) -> Rect {
    let Some((step, length)) = progress(input, origin.width, references) else {
        return origin;
    };
    let area = input.work_area;
    let limit = length as i32;
    let width = target.width;
    if width <= limit {
        return origin;
    }
    // 统一从原框走向常规放大的目标，避免分数与宽度同时减量。
    let height = target.height.max(origin.height);
    let grow = |a: i32, b: i32| a + ((i64::from(b - a) * step + length / 2) / length) as i32;
    let width = grow(origin.width, width).max(limit);
    let scaled = i64::from(origin.height) * i64::from(width) / i64::from(origin.width);
    let height = grow(origin.height, height).max(scaled.min(i64::from(height)) as i32);
    let size = Size { width, height };
    // 宽度已经退出补宽范围。复查原门槛，确保再算时也不会切到另一档。
    let score = score_size(size, Size::of(area), input.dpi, None, input.preference);
    if target_score - score >= MIN_SIZE_GAIN {
        return origin;
    }
    place(input, origin, size, step, length)
}

fn place(input: &ComfortInput, origin: Rect, size: Size, step: i64, length: i64) -> Rect {
    let area = input.work_area;
    let margins = work_area_margins(origin, area);
    let edge = logical_to_px(EDGE_CRAMP_DIPS, input.dpi);
    let near_x = margins.left.min(margins.right) <= edge;
    let near_y = margins.top.min(margins.bottom) <= edge;
    let ideal = ideal_position(size, area, input.preference);

    // 用放大后的剩余空间保留原留白比例。贴边时先沿边移动，再离开边界，
    // 避免只补宽几个像素却因为两轴都不平衡而突然挪到中央。
    let offset = |a: i32, b: i32, span: i32| {
        (i64::from(a) * i64::from(span) / i64::from((a + b).max(1))) as i32
    };
    let x = area.x + offset(margins.left, margins.right, area.width - size.width);
    let y = area.y + offset(margins.top, margins.bottom, area.height - size.height);
    let slide = |a: i32, b: i32, t: i64| {
        a + ((i64::from(b) - i64::from(a)) * t.clamp(0, length) / length) as i32
    };
    // 横向变化占中间一半，让贴边的纵向移动与它有一段重叠，避免在角落突然换轴。
    let y_step = if near_x {
        2 * step
    } else if near_y {
        2 * step - length
    } else {
        step
    };
    let frame = Rect {
        x: slide(x, ideal.x, 2 * step - length / 2),
        y: slide(y, ideal.y, y_step),
        ..ideal
    };
    choose_position(
        &ComfortInput {
            current_frame: frame,
            ..input.clone()
        },
        size,
        0,
    )
}
