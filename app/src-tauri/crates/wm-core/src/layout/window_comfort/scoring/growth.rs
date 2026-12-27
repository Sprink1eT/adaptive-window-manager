//! 仅凭外框且有满分参考时，越接近保持区，越少改变宽高。

use super::super::trial::{approach, closer_full_frame};
use super::{
    balanced_position, choose_position, logical_to_px, score_size, CandidateSize, ComfortInput,
    Rect, Size, FULL_VISUAL_SCORE, MIN_MOVE_DIPS, MIN_SIZE_GAIN,
};
use crate::window_write::READBACK_TOLERANCE_PX;

// 同分时可能随一像素切换目标。两轴一起放大时，只用所有满分档位共有的余量。
fn growth_room(start: Size, references: &[CandidateSize]) -> i32 {
    references
        .iter()
        .map(|c| (c.size.width - start.width).min(c.size.height - start.height))
        .min()
        .unwrap_or(0)
        .max(0)
}

// 保持原宽补到比例平台的上界时，覆盖率也应够用，且所有满分参考都容得下这个高度。
// 只借这段范围计算过渡余量，不把估算的高度当作应用展示证据或直接拿来改窗。
fn height_room(input: &ComfortInput, start: Size, references: &[CandidateSize]) -> i32 {
    let height = (i64::from(start.width) * 1000 / super::MAX_RATIO_MILLI) as i32;
    if height <= start.height {
        return 0;
    }
    let area = i128::from(input.work_area.width) * i128::from(input.work_area.height);
    let width = i128::from(start.width);
    let (coverage, _) = super::coverage_plateau_permille(input.preference.density_bias);
    let required = area * i128::from(coverage) / (1000 * width);
    let shortest = references.iter().map(|c| c.size.height).min().unwrap_or(0);
    // 各边界都按像素逐渐退出。起点覆盖不足四分之一时，保留小窗原有的放大路径。
    (height - start.height)
        .min(shortest - height)
        .min((i128::from(height) - required).max(0) as i32)
        .min((i128::from(start.height) - area / (4 * width)).max(0) as i32)
        .max(0)
}

fn first_leg(start: Size, middle: Rect) -> i32 {
    (middle.width - start.width)
        .abs()
        .max(middle.height - start.height)
}

// 覆盖工作区 1/4 时，覆盖率一项仍差 88 分，尚未进入保持区。在这里撤掉额外推进，
// 可沿用临界处的平滑路径。留出这段范围的后三分之一过渡，避免一步切到宽松目标。
fn small_window_advance(start: Size, area: Rect, length: i32) -> i64 {
    let total = i128::from(area.width) * i128::from(area.height);
    let occupied = i128::from(start.width) * i128::from(start.height);
    // 覆盖不超过 1/6 时走完两段。不先取整覆盖率，避免相邻一像素让进度跳一档。
    let weight = (3 * (total - 4 * occupied)).clamp(0, total);
    (2 * i128::from(length) * weight / total) as i64
}

// 无论是只调位置，还是放大后的中间尺寸，复算都应使用同一条位置平衡带。
pub(super) fn position_slack(
    input: &ComfortInput,
    size: Size,
    score: i32,
    references: &[CandidateSize],
) -> i32 {
    let gap = (FULL_VISUAL_SCORE - score).clamp(0, MIN_SIZE_GAIN);
    let room = growth_room(size, references).max(height_room(input, size, references));
    if room == 0 || gap == 0 {
        return 0;
    }
    // 任一档位的第一段接近两倍余量时，逐渐恢复原位置规则，避免在换档时突然换位。
    let origin = Rect {
        width: size.width,
        height: size.height,
        ..input.work_area
    };
    let longest = references
        .iter()
        .map(|c| {
            let goal = Rect {
                width: c.size.width,
                height: c.size.height,
                ..origin
            };
            first_leg(size, closer_full_frame(input, origin, goal))
        })
        .max()
        .unwrap_or(0);
    let available = (room.saturating_mul(2) - longest).clamp(0, room);
    // 越接近满分，越少额外留白。计算乘积时加宽，最终余量限于物理像素范围。
    let slack = 2 * i64::from(available) * i64::from(gap) / i64::from(MIN_SIZE_GAIN);
    slack.min(i64::from(i32::MAX)) as i32
}

pub(super) fn ease(
    input: &ComfortInput,
    start: Size,
    references: &[CandidateSize],
    base: Rect,
    goal: Rect,
    less_resize: bool,
) -> Rect {
    let joint = growth_room(start, references);
    let room = joint.max(height_room(input, start, references));
    if room == 0 {
        return goal;
    }

    let area = input.work_area;
    let current = input.current_frame;
    let origin = Rect {
        x: current.x.clamp(area.x, area.x + area.width - start.width),
        y: current.y.clamp(area.y, area.y + area.height - start.height),
        width: start.width,
        height: start.height,
    };
    // 前半段共同接近少改方案，后半段才走向各自的目标。起点未满分，第一段必有长度。
    let middle = closer_full_frame(input, origin, base);
    let length = first_leg(start, middle);

    let interpolate = |from: Rect, to: Rect, step: i64, length: i32| {
        let n = i64::from(length);
        let lerp = |a: i32, b: i32| {
            let d = i64::from(b) - i64::from(a);
            a + ((d * step + d.signum() * n / 2) / n) as i32
        };
        let mut frame = Rect {
            x: lerp(from.x, to.x),
            y: lerp(from.y, to.y),
            width: lerp(from.width, to.width),
            height: lerp(from.height, to.height),
        };
        if from == origin && to.width < from.width {
            // 第一段要缩宽时，沿中间点的比例先多补高，尽量留住已有宽度。
            // 不超过这段的终点高度，给右边和下边留足地方。
            let w = i64::from(frame.width);
            let h = i64::from(frame.height);
            let width = i64::from(from.width).min(i64::from(to.height) * w / h);
            frame.width = width as i32;
            frame.height = ((width * h + w / 2) / w) as i32;
            frame.x = frame.x.min(area.x + area.width - frame.width);
            frame.y = frame.y.min(area.y + area.height - frame.height);
        }
        frame
    };

    // 外观参考不随起点变化。合法中间点复算时自己就是最近项，距满分不到一次触发量即可停住。
    let score = |frame| {
        score_size(
            Size::of(frame),
            Size::of(area),
            input.dpi,
            None,
            input.preference,
        )
    };
    let enter = |target, len| {
        approach(len, 0, |step| {
            FULL_VISUAL_SCORE - score(interpolate(origin, target, step.into(), len)) < MIN_SIZE_GAIN
        })
    };
    let first = enter(middle, length);
    // 进入保持区后再走同样远。余量不足时，逐渐恢复原目标。
    let steps =
        |first: i32, len: i32, room: i32| 2 * i64::from(first.max(len - room.saturating_mul(2)));
    let mut advance = steps(first, length, room);
    if room > joint {
        // 换档可能从缩宽变成加宽。各条路径按自身长度换算进度，共用足以让每条路径
        // 停稳的最大进度，避免在换档处突然向前或退后。最多走到原来的位置。
        for c in references {
            if c.size == Size::of(base) {
                continue;
            }
            let goal = Rect {
                width: c.size.width,
                height: c.size.height,
                ..origin
            };
            let other = closer_full_frame(input, origin, goal);
            let len = first_leg(start, other);
            let progress = steps(enter(other, len), len, room);
            advance = advance.max(progress * i64::from(length) / i64::from(len));
        }
        advance = advance.min(steps(first, length, joint));
    }
    if !less_resize {
        advance = advance.max(small_window_advance(start, area, length));
    }
    let at = |from, to, step| interpolate(from, to, step, length);
    let mut frame = if advance <= i64::from(READBACK_TOLERANCE_PX) {
        // 仅有读回容差内的尺寸变化时，从原位置判断是否需要平移。
        Rect {
            x: origin.x,
            y: origin.y,
            ..at(origin, middle, first.into())
        }
    } else if advance < i64::from(length) {
        at(origin, middle, advance)
    } else {
        at(middle, goal, advance - i64::from(length))
    };
    if frame == goal {
        return goal;
    }
    // 逻辑像素取整可能让比例分暂时回落，退回搜索时已核实的点。
    let mut frame_score = score(frame);
    if FULL_VISUAL_SCORE - frame_score >= MIN_SIZE_GAIN {
        frame = at(origin, middle, first.into());
        frame_score = score(frame);
    }
    let slack = position_slack(input, Size::of(frame), frame_score, references);
    settle_position(input, frame, slack)
}

fn settle_position(input: &ComfortInput, frame: Rect, slack: i32) -> Rect {
    // 两轴一起靠近，较近的一轴进入稳定范围即停，避免在贴角处突然换轴。
    let near = balanced_position(frame, input.work_area);
    let dx = near.x - frame.x;
    let dy = near.y - frame.y;
    let limit = (logical_to_px(MIN_MOVE_DIPS, input.dpi) - 1).saturating_add(slack);
    let shift = (dx.abs().min(dy.abs()) - limit).max(0);
    let frame = Rect {
        x: frame.x + shift * dx.signum(),
        y: frame.y + shift * dy.signum(),
        ..frame
    };
    choose_position(
        &ComfortInput {
            current_frame: frame,
            ..input.clone()
        },
        Size::of(frame),
        slack,
        0,
    )
}
