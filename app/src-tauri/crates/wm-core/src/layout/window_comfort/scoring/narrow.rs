//! 当所有参考都太宽、分数被压低时，另看极窄窗口是否还有补宽空间。

use super::{
    choose_position, ideal_position, logical_to_px, score_size, work_area_margins, CandidateSize,
    ComfortInput, Rect, Size, EDGE_CRAMP_DIPS, MAX_HEIGHT_DIP, MAX_RATIO_MILLI, MAX_WIDTH_DIP,
    MIN_SIZE_GAIN, MIN_WIDTH_DIP,
};

// 超宽屏的最窄参考（工作区 48% × 72%）仍超出有效比例时，左右多出的空间
// 不一定要由小窗承担。以这个差额放宽平衡带，窗宽接近工作区四分之一时收回。
// 补宽起点和建议框用各自的尺寸与分数，保证按同一规则复算还能停在原处。
pub(super) fn position_room(input: &ComfortInput, size: Size, gain: i32) -> i32 {
    let area = input.work_area;
    let width = i64::from(area.width) * 48 / 100;
    let height = i64::from(area.height) * 72 / 100;
    let extra = width - height * MAX_RATIO_MILLI / 1000;
    let room = extra.min(i64::from(area.width / 4 - size.width)).max(0);
    let remaining = MIN_SIZE_GAIN - gain.clamp(0, MIN_SIZE_GAIN);
    // 跨过原门槛前最后一分就接回原位置规则。
    (room * i64::from((remaining - 1).max(0)) / i64::from(MIN_SIZE_GAIN - 1)) as i32
}

pub(super) fn widen(
    input: &ComfortInput,
    origin: Rect,
    references: &[CandidateSize],
    target: Size,
    target_score: i32,
    start_score: i32,
) -> Rect {
    let area = input.work_area;
    let limit = logical_to_px(MIN_WIDTH_DIP, input.dpi).min(area.width / 4);
    if origin.width >= limit
        || references
            .iter()
            .any(|r| i64::from(r.size.width) * 1000 <= i64::from(r.size.height) * MAX_RATIO_MILLI)
    {
        return origin;
    }

    // 参考本身可能已超过有效宽度和比例的平台。只有原收益接近触发值时
    // 才逐渐用完整参考，避免下一像素接上原有放大路径时突变。
    let gain = i64::from((target_score - start_score).clamp(0, MIN_SIZE_GAIN));
    let toward = |value: i32, upper: i32| {
        let cap = value.min(upper);
        cap + (i64::from(value - cap) * gain / i64::from(MIN_SIZE_GAIN)) as i32
    };
    let height = toward(target.height, logical_to_px(MAX_HEIGHT_DIP, input.dpi)).max(origin.height);
    let bound = (i64::from(height) * MAX_RATIO_MILLI / 1000)
        .min(i64::from(logical_to_px(MAX_WIDTH_DIP, input.dpi))) as i32;
    let width = toward(target.width, bound);
    if width <= limit {
        return origin;
    }

    // 沿用小窗最后三分之一逐渐减量的做法。只补宽或放大，不能为了多看一列丢掉原有高度。
    let length = i64::from(limit);
    let step = (3 * i64::from(limit - origin.width)).min(length);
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
    let room = position_room(input, size, target_score - score);
    place(input, origin, size, step, length, gain, room)
}

fn place(
    input: &ComfortInput,
    origin: Rect,
    size: Size,
    step: i64,
    length: i64,
    gain: i64,
    room: i32,
) -> Rect {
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
    // 和补宽共用收益比例。越接近原放大门槛，越少偏离原来的移动进度，
    // 否则跨过门槛时，尺寸接近的两个窗口仍可能相距很远。
    let adjust = |delta: i64| delta * (i64::from(MIN_SIZE_GAIN) - gain) / i64::from(MIN_SIZE_GAIN);
    // 横移仍占中间一半，起步时少走一些，逐渐追上，避免只补部分宽度却横移过远。
    let progress = (2 * step - length / 2).clamp(0, length);
    let x_step = progress - adjust(progress * (length - progress) / (2 * length));
    // 只贴上下边时，等横移开始再动，但提前靠近纵向目标。
    // 否则刚离开左右边，一边已移到纵向平衡带，另一边却还留在上下边。
    let y_step = if near_x {
        2 * step
    } else if near_y {
        let late = (2 * step - length).max(0);
        late + adjust((2 * progress).min(length) - late)
    } else {
        step
    };
    // 起点离原门槛较远时，纵移随补宽进度走，避免一次贴边判断就切换整段行程。
    let y_step = y_step + adjust(step - y_step);
    let frame = Rect {
        x: slide(x, ideal.x, x_step),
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
        room,
    )
}
