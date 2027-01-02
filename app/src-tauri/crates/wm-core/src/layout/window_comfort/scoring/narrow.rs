//! 当所有参考都太宽、分数被压低时，另看极窄窗口是否还有补宽空间。

use super::{
    choose_position, ideal_position, logical_to_px, score_size, work_area_margins, CandidateSize,
    ComfortInput, Rect, Size, MAX_HEIGHT_DIP, MAX_RATIO_MILLI, MAX_WIDTH_DIP, MIN_MOVE_DIPS,
    MIN_SIZE_GAIN, MIN_WIDTH_DIP,
};

// 放大收益接近触发值时逐渐接回原位置规则，避免在门槛两边相距太远。
// 沿用小窗最后三分之一过渡，门槛前一分就撤掉额外的保留量。
fn preserve(delta: i64, gain: i64, corner: bool) -> i64 {
    let range = i64::from(MIN_SIZE_GAIN - 1);
    let t = (3 * (range - gain)).clamp(0, range);
    if corner {
        // 两轴都已补过角落留白时，用两端斜率为零的平滑插值，
        // 避免快接回原摆放时又把窗口往角落拉回一截。
        delta * t * t * (3 * range - 2 * t) / (range * range * range)
    } else {
        delta * t / range
    }
}

// 超宽屏的最窄参考（工作区 48% × 72%）仍超出有效比例时，左右多出的空间
// 不一定要由小窗承担。一般以这个差额放宽平衡带，窗宽接近工作区四分之一时收回。
// 补宽起点和建议框用各自的尺寸与分数，保证按同一规则复算还能停在原处。
pub(super) fn position_room(input: &ComfortInput, frame: Rect, gain: i32) -> i32 {
    let area = input.work_area;
    let width = i64::from(area.width) * 48 / 100;
    let height = i64::from(area.height) * 72 / 100;
    let extra = width - height * MAX_RATIO_MILLI / 1000;
    let gap = i64::from(area.width / 4 - frame.width);
    let mut room = preserve(gap.min(extra).max(0), i64::from(gain), false);
    // 贴边留白只取决于几何位置。若再按尺寸收益扣减，刚离开下沿就可能被推向中央。
    // 刚离开左右贴边带时，纵向可以保留至多一半的上下空白。离侧边每远一像素，
    // 就少保留一像素。只在纵移时使用，横坐标不变，复算仍会得到同样的余量。
    if extra > 0 && super::frame_inside_work_area(frame, area) {
        let balanced = super::balanced_position(frame, area);
        if frame.y.abs_diff(balanced.y) <= frame.x.abs_diff(balanced.x) {
            let m = work_area_margins(frame, area);
            let edge = logical_to_px(super::EDGE_CRAMP_DIPS, input.dpi);
            let distance = (m.left.min(m.right) - edge).max(0);
            let vertical = i64::from((area.height - frame.height) / 2);
            let allowance = vertical.min(width - i64::from(frame.width)).min(extra);
            room = room.max(allowance - i64::from(distance));
        }
    }
    room as i32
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
    place(
        input,
        origin,
        size,
        step,
        length,
        gain,
        target_score - score,
    )
}

fn place(
    input: &ComfortInput,
    origin: Rect,
    size: Size,
    step: i64,
    length: i64,
    gain: i64,
    final_gain: i32,
) -> Rect {
    let area = input.work_area;
    // 纵向沿用实际留白，横向按收益逐步接回原有摆放。避免先按原尺寸调整纵向位置，
    // 再按新尺寸调整一次，让贴边处一像素的差异放大为整段移动。
    let raw = input.current_frame;
    let origin = if Size::of(raw) == Size::of(origin) && super::frame_inside_work_area(raw, area) {
        let dx = i64::from(raw.x) - i64::from(origin.x);
        let corner = raw.x != origin.x && raw.y != origin.y;
        Rect {
            x: (i64::from(origin.x) + preserve(dx, gain, corner)) as i32,
            y: raw.y,
            ..origin
        }
    } else {
        origin
    };
    let margins = work_area_margins(origin, area);
    let minimum = logical_to_px(MIN_MOVE_DIPS, input.dpi);
    let ideal = ideal_position(size, area, input.preference);

    // 用放大后的剩余空间保留原留白比例。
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
    // 纵移不再按是否贴边换序。若上下各留一次微移的空间已很紧，就晚些动；
    // 有余地时逐渐提前，让横移开始时纵向已经靠近平衡区。
    let lead = step.min(length - step) * gain / i64::from(MIN_SIZE_GAIN);
    let span = i64::from(minimum);
    let space = (i64::from(area.height - size.height) - 2 * span).clamp(0, span);
    let y_step = step + lead * (2 * space - span) / span;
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
        // 只移到下一次计算已经可以停稳的位置，不用再走完微移容差。
        position_room(input, frame, final_gain).max(minimum - 1),
    )
}
