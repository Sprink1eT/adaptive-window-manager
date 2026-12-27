//! #397 窗边提示的原生绘制。图形坐标用 DIP，最后一步按物理像素取样。
use wm_core::frame_geometry::Rect;

pub const PREVIOUS: &str = "上一窗口的操作结果已更新，请查看适窗面板";

#[derive(Clone, Copy)]
pub enum Reply<'a> {
    Kept,
    Adjusted(&'a str),
    Undone,
    Info(&'a str),
}

impl<'a> From<&'a str> for Reply<'a> {
    fn from(reason: &'a str) -> Self {
        Self::Info(reason)
    }
}

impl<'a> Reply<'a> {
    // 切换保护先于排版。贴签空间不足时只允许简化这里选定的内容。
    pub fn caption(self, switched: bool) -> (Mark, &'a str) {
        if switched {
            return (Mark::Info, PREVIOUS);
        }
        match self {
            Self::Kept => (Mark::Kept, "先保留原样"),
            Self::Adjusted(msg) => (Mark::Adjusted, msg),
            Self::Undone => (Mark::Undone, "已撤销调整"),
            Self::Info(msg) => (Mark::Info, msg),
        }
    }

    pub fn text(self) -> &'a str {
        match self {
            Self::Kept => "没有明显改善，暂时保留原样",
            Self::Adjusted(msg) | Self::Info(msg) => msg,
            Self::Undone => "已撤销，恢复到调整前的位置和大小",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Kept,
    Adjusted,
    Undone,
    Info,
}

impl Mark {
    // 每次按实际字体测整句。状态取自操作结果，不靠提示里有没有“已调整”等字判断。
    pub fn fit<T>(self, full: &str, mut try_line: impl FnMut(&str) -> Option<T>) -> Option<T> {
        if let Some(line) = try_line(full) {
            return Some(line);
        }
        let short = match self {
            Self::Adjusted => {
                // 只提取本程序已确认的目标宽高。格式变化时宁可省去数字，也不猜哪组是结果。
                if let Some((label, size)) = adjusted_size(full) {
                    if let Some(line) = try_line(&format!("{label} · {size}"))
                        .or_else(|| try_line(&format!("已调整 {}", size.replace(' ', ""))))
                    {
                        return Some(line);
                    }
                } else if full == "已调整位置，大小不变" {
                    return try_line("已调整位置").or_else(|| try_line("已调整"));
                }
                "已调整"
            }
            Self::Kept => return try_line("保留原样").or_else(|| try_line("保留")),
            Self::Undone => "已撤销",
            // 只认已核实下限的完整回执。部分生效、未确认等信息不能据字眼推断结果。
            Self::Info if full == "建议低于应用的尺寸下限，未调整。" => {
                return try_line("低于下限，未调整").or_else(|| try_line("未调整"))
            }
            Self::Info if full == PREVIOUS => {
                return try_line("上一窗口 · 见面板").or_else(|| try_line("见面板"))
            }
            Self::Info => return try_line("需核对 · 见面板").or_else(|| try_line("需核对")),
        };
        try_line(short)
    }

    // 同 Signal.tsx 的 24 × 24 笔画坐标。保持只说明本次不动，仍需配合原因文字。
    fn ink(self, x: f32, y: f32, time: f32, scale: f32) -> f32 {
        let line = |a: f32, b: f32, c: f32, d: f32, progress: f32| {
            let (u, v) = (c - a, d - b);
            let t =
                (((x - a) * u + (y - b) * v) / (u * u + v * v)).clamp(0., progress.clamp(0., 1.));
            let (dx, dy) = (x - a - t * u, y - b - t * v);
            (dx * dx + dy * dy).sqrt()
        };
        // 回转箭头原路径的墨迹中点在 (11.5, 11.5)，与勾的中点一同对齐到 (12, 12)。
        let distance = match self {
            Self::Kept => line(4.65, 12.5, 9.5, 17.2, time * 3.).min(if time > 1. / 3. {
                line(9.5, 17.2, 19.35, 6.8, (time * 3. - 1.) / 2.)
            } else {
                f32::MAX
            }),
            Self::Adjusted => line(3., 12., 21., 12., 1.)
                .min(line(3., 12., 7.6, 7.35, time))
                .min(line(3., 12., 7.6, 16.65, time))
                .min(line(21., 12., 16.4, 7.35, time))
                .min(line(21., 12., 16.4, 16.65, time)),
            Self::Undone => {
                let corner = if x >= 14.5 && y <= 15.5 {
                    (((x - 14.5).powi(2) + (y - 15.5).powi(2)).sqrt() - 5.).abs()
                } else {
                    f32::MAX
                };
                corner
                    .min(line(4.5, 10.5, 9.5, 5.5, time))
                    .min(line(4.5, 10.5, 9.5, 15.5, time))
                    .min(line(4.5, 10.5, 14.5, 10.5, 1.))
                    .min(line(19.5, 15.5, 19.5, 18.5, 1.))
            }
            Self::Info => line(12., 6., 12., 6.2, 1.).min(line(12., 11., 12., 18., 1.)),
        };
        let radius = if matches!(self, Self::Kept | Self::Info) {
            1.425
        } else {
            1.125
        };
        ((radius - distance) * scale * 0.75 + 0.5).clamp(0., 1.) * (time * 6.).min(1.)
    }
}

fn adjusted_size(full: &str) -> Option<(&str, &str)> {
    let (label, sizes) = full.split_once('·')?;
    let (_, size) = sizes.split_once('→')?;
    let (w, h) = size.split_once('×')?;
    let valid = |v: &str| v.trim().parse::<i32>().is_ok_and(|n| n > 0);
    (valid(w) && valid(h)).then_some((label.trim(), size.trim()))
}

#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub bounds: Rect,
    scale: f32,
    above: bool,
}

impl Card {
    // 外侧 5 DIP 留给阴影。只在同一块画布里展开，不逐帧移动 HWND。
    pub fn new(work: [i32; 4], frame: [i32; 4], dpi: u32, text_width: i32) -> Option<Self> {
        if !(96..=768).contains(&dpi) || text_width <= 0 {
            return None;
        }
        let [left, top, right, bottom] = work;
        let [x, y, end, lower] = frame;
        let x = x.max(left);
        let y = y.max(top);
        let visible = end.min(right).checked_sub(x)?;
        let room = lower.min(bottom).checked_sub(y)?;
        if visible <= 0 || room <= 0 {
            return None;
        }
        let scale = dpi as f32 / 96.;
        let px = |v: f32| (v * scale).round() as i32;
        let height = px(34.);
        let outside = y.checked_sub(height).filter(|&ty| ty >= top);
        // 上方不横贯整扇窗。内侧多留两端给标题控件，具体位置因应用而异。
        // 合计留白只取整一次，避免可见宽多一像素时反而放不下原来的提示。
        let margins = if outside.is_some() {
            (visible / 5).clamp(px(24.), px(96.))
        } else {
            (visible / 2).clamp(px(96.), px(288.))
        };
        // 175% 时两侧需分别取整。宽度不够就换整句，绝不截掉末尾的数字或否定词。
        let width = text_width.checked_add(px(34.) + px(13.))?.max(px(72.));
        if width > visible - margins || (outside.is_none() && room < height) {
            return None;
        }
        Some(Self {
            bounds: Rect {
                x: x + (visible - width) / 2,
                y: outside.unwrap_or(y),
                width,
                height,
            },
            scale,
            above: outside.is_some(),
        })
    }

    pub fn text_insets(self) -> (i32, i32) {
        // 5 阴影 + 3 内边 + 18 色块 + 8 字距，文字右侧同样留 8。
        (
            (34. * self.scale).round() as i32,
            (13. * self.scale).round() as i32,
        )
    }

    // 只在准备时找一次有墨的范围，消掉字体上下留白和两端字距。以色块右缘和底板右缘之间为中心。
    pub fn center_text(self, text: &mut [u8]) -> Option<()> {
        let w = self.bounds.width;
        let mut first = w;
        let mut last = 0;
        let top = text.iter().position(|&v| v > 16)? as i32 / w;
        let bottom = text.iter().rposition(|&v| v > 16)? as i32 / w;
        for row in text.chunks_exact(w as usize) {
            if let Some(x) = row.iter().position(|&v| v > 16) {
                first = first.min(x as i32);
                last = last.max(row.iter().rposition(|&v| v > 16)? as i32);
            }
        }
        let target = w as f32 + 21. * self.scale;
        let dx = ((target - (first + last + 1) as f32) / 2.).round() as i32;
        let dy = (self.bounds.height - top - bottom - 1).div_euclid(2);
        let shift = (dy * w + dx).rem_euclid(text.len() as i32);
        text.rotate_right(shift as usize);
        Some(())
    }

    // 同一张顶向下画布。整块从窗沿后面升起，贴顶时反向。只对两端弯角求超椭圆。
    pub fn draw(self, style: &Style, motion: Motion, text: &[u8], pixels: &mut [u32]) {
        let scale = self.scale;
        let stride = self.bounds.width as usize;
        let canvas = stride as f32 / scale;
        let width = 24. + (canvas - 34.) * motion.spread;
        let left = (canvas - width) * 0.5;
        let height = self.bounds.height as f32 / scale;
        let travel = (height * 0.5 + 12.) * motion.travel;
        let top = height * 0.5 - 12. + if self.above { travel } else { -travel };
        let mask = |d: f32| (0.5 - d * scale).clamp(0., 1.);
        let skip = ((left - 5.) * scale) as usize;
        for (j, row) in pixels.chunks_exact_mut(stride).enumerate() {
            let y = (j as f32 + 0.5) / scale - top;
            let edge_y = y.min(24. - y);
            if edge_y <= -5. {
                row.fill(0);
                continue;
            }
            row[..skip].fill(0);
            row[stride - skip..].fill(0);
            // 亮边和色块上的一层微光来自本地调色。高对比时只用系统实色。
            let chip = if style.glass {
                blend(style.chip, [255.; 3], 0.10 * (1. - y / 15.).max(0.))
            } else {
                style.chip
            };
            // 长回执的中段只在字形处调色。每行的平直底色和投影各算一次。
            let mut background = None;
            for (i, pixel) in row.iter_mut().enumerate().take(stride - skip).skip(skip) {
                let x = (i as f32 + 0.5) / scale - left;
                let ink = if motion.text > 0. {
                    text[j * stride + i]
                } else {
                    0
                };
                let flat = ink == 0 && x > 22. && x <= width - 9.8;
                if flat {
                    if let Some(color) = background {
                        *pixel = color;
                        continue;
                    }
                }
                let d = corner(x.min(width - x), edge_y, 9.8);
                let plate = mask(d);
                let shade = if style.glass {
                    0.16 * (1. - plate) * (1. - d / 5.).clamp(0., 1.).powi(2)
                } else {
                    0.
                };
                let inside = mask(d + 1.);
                let mut rgb = blend(style.edge, style.paper, inside);
                let mut alpha = if style.glass {
                    0.76 + 0.20 * inside
                } else {
                    1.
                };
                if x <= 22. {
                    let coverage = mask(corner(x.min(24. - x) - 3., edge_y - 3., 6.));
                    if coverage > 0. {
                        let stroke =
                            style
                                .mark
                                .ink((x - 3.) / 0.75, (y - 3.) / 0.75, motion.pen, scale);
                        rgb = blend(rgb, blend(chip, style.stroke, stroke), coverage);
                        alpha += (1. - alpha) * coverage;
                    }
                } else if ink != 0 && x < width - 4. {
                    let ink = ink as f32 / 255. * motion.text;
                    rgb = blend(rgb, style.text, ink);
                    alpha += (1. - alpha) * ink;
                }
                let opacity = plate * alpha;
                let [r, g, b] = rgb.map(|value| (value * opacity).round() as u8);
                *pixel = u32::from_be_bytes([((opacity + shade) * 255.).round() as u8, r, g, b]);
                if flat {
                    background = Some(*pixel);
                }
            }
        }
    }
}

// 对应预览的 superellipse(1.4)，指数 2^1.4 ≈ 2.64。外 9.8 / 内 6 的直边与对角线都留约 3 DIP。
fn corner(x: f32, y: f32, radius: f32) -> f32 {
    if x >= radius || y >= radius {
        -x.min(y)
    } else {
        ((radius - x).powf(2.64) + (radius - y).powf(2.64)).powf(1. / 2.64) - radius
    }
}

pub type Rgb = [f32; 3];

fn blend(from: Rgb, to: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
}

pub struct Style {
    pub mark: Mark,
    pub glass: bool,
    pub paper: Rgb,
    pub edge: Rgb,
    pub text: Rgb,
    pub chip: Rgb,
    pub stroke: Rgb,
}

impl Style {
    pub fn light(mark: Mark) -> Self {
        // 取自 tokens.ts 的浅色纸面、分隔线、墨色、signGood 与 signChoice。
        Style {
            mark,
            glass: true,
            paper: [255.; 3],
            edge: [226., 223., 215.],
            text: [28., 27., 25.],
            chip: match mark {
                Mark::Kept => [25., 128., 95.],
                Mark::Adjusted | Mark::Undone => [57., 115., 170.],
                Mark::Info => [106., 102., 94.],
            },
            stroke: [255.; 3],
        }
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub struct Motion {
    pub visibility: f32,
    travel: f32,
    spread: f32,
    text: f32,
    pen: f32,
}

impl Motion {
    pub const OPEN: Self = Self {
        visibility: 1.,
        travel: 0.,
        spread: 1.,
        text: 1.,
        pen: 1.,
    };

    pub fn at(ms: u128, animate: bool) -> Option<Self> {
        if ms >= 3200 {
            return None;
        }
        if !animate {
            return Some(Self::OPEN);
        }
        let t = |start: f32, length: f32| ((ms as f32 - start) / length).clamp(0., 1.);
        let ease = |x: f32| 1. - (1. - x).powi(3);
        // 探出时先显形再落稳。轻勾起笔、转折、收笔，最后一段与横向展开交叠。
        let pen = t(105., 315.);
        Some(Self {
            visibility: ease(t(0., 190.)) * ease(1. - t(2960., 240.)),
            travel: (1. - t(0., 295.)).powi(3) + t(2870., 330.).powi(3),
            pen: pen * pen * (3. - 2. * pen),
            spread: ease(t(330., 245.)) * (1. - ease(t(2570., 300.))),
            // 文字只在完全展开时淡入淡出，避免动画中途裁断汉字。
            text: ease(t(575., 125.)) * (1. - t(2445., 125.)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_windows_hides_the_old_dimensions_and_operation() {
        let size = Reply::Adjusted("已调整  ·  800 × 600 → 960 × 650");
        assert_eq!(size.caption(false), (Mark::Adjusted, size.text()));
        let skipped = Reply::from("窗口已变化，本次跳过。");
        assert_eq!(skipped.caption(false), (Mark::Info, skipped.text()));
        for reply in [size, skipped, Reply::Kept, Reply::Undone] {
            assert_eq!(reply.caption(true), (Mark::Info, PREVIOUS));
        }
    }

    #[test]
    fn short_receipts_preserve_the_outcome_and_only_the_final_size() {
        let fit = |reply: Reply, switched, limit| {
            let (mark, msg) = reply.caption(switched);
            mark.fit(msg, |s| (s.chars().count() <= limit).then(|| s.to_owned()))
        };
        let adjusted = Reply::Adjusted("已按下限重算并调整  ·  980 × 695 → 783 × 686");
        assert_eq!(fit(adjusted, false, 80).unwrap(), adjusted.text());
        assert_eq!(
            fit(adjusted, false, 24).unwrap(),
            "已按下限重算并调整 · 783 × 686"
        );
        assert_eq!(fit(adjusted, false, 12).unwrap(), "已调整 783×686");
        let moved = Reply::Adjusted("已调整位置，大小不变");
        assert_eq!(fit(moved, false, 6).unwrap(), "已调整位置");
        assert_eq!(fit(Reply::Kept, false, 6).unwrap(), "先保留原样");
        assert_eq!(fit(Reply::Undone, false, 6).unwrap(), "已撤销调整");
        let blocked = Reply::Info("建议低于应用的尺寸下限，未调整。");
        assert_eq!(fit(blocked, false, 8).unwrap(), "低于下限，未调整");
        for (reply, expected) in [
            (adjusted, "已调整"),
            (Reply::Kept, "保留"),
            (Reply::Undone, "已撤销"),
            (Reply::Info("尚未确认最终位置。请核对。"), "需核对"),
            (blocked, "未调整"),
            (Reply::Info("无法核实应用的尺寸下限，未调整。"), "需核对"),
        ] {
            assert_eq!(fit(reply, false, 3).unwrap(), expected);
            assert_eq!(fit(reply, true, 3).unwrap(), "见面板");
            assert_eq!(fit(reply, false, 1), None);
        }
    }

    #[test]
    fn visible_frame_anchors_the_signal_even_on_scaled_negative_screens() {
        let work = [-2048, 0, 0, 1080];
        for dpi in [96, 120, 144, 168, 192, 216] {
            let card = Card::new(work, [-1710, 150, -410, 720], dpi, 321).unwrap();
            let b = card.bounds;
            assert!((2 * b.x + b.width + 2120).abs() <= 1);
            assert_eq!(b.y + b.height, 150);
            let (left, right) = card.text_insets();
            assert_eq!(b.width - left - right, 321);

            // 原先给 180 宽的贴顶窗口显示 321 宽的文字，提示会伸到旁边的窗口。
            assert!(Card::new(work, [-180, 1, 0, 750], dpi, 321).is_none());
            let w = 320 * dpi as i32 / 96;
            let top = Card::new(work, [-w, 1, 0, 750], dpi, 95 * dpi as i32 / 96).unwrap();
            assert!(!top.above);
            assert_eq!(top.bounds.y, 1);
            assert!(top.bounds.width <= w / 2);
            assert!((2 * top.bounds.x + top.bounds.width + w).abs() <= 1);
        }
        let fits = |w: i32| Card::new(work, [-w, 0, 0, 600], 96, 60).is_some();
        assert!((211..=214).map(fits).is_sorted());
        let tiny = [0, 0, 155, 270];
        assert!(Card::new(tiny, tiny, 192, 300).is_none());
        assert!(Card::new(work, [-400, 1, 0, 30], 96, 30).is_none());
        // 只用工作区内可见的部分，贴顶时两端都留出空间。
        let clipped = Card::new(work, [-301, 0, 250, 200], 96, 80).unwrap().bounds;
        assert!(clipped.x >= -226 && clipped.x + clipped.width <= -75);
    }

    #[test]
    fn one_stroke_then_words_and_a_quiet_exit() {
        let at = |ms| Motion::at(ms, true).unwrap();
        assert_eq!(at(0).visibility, 0.);
        assert!(at(200).pen < 1. / 3. && at(250).pen > 1. / 3.);
        assert!(at(250).pen < 0.5 && at(250).spread == 0.);
        assert!(at(350).pen < 1. && at(350).spread > 0.);
        assert!(at(415).spread > 0. && at(415).text == 0.);
        assert_eq!(at(700), Motion::OPEN);
        for ms in 0..3200 {
            assert!(at(ms).text == 0. || at(ms).spread == 1.);
        }
        assert_eq!(at(2400), Motion::OPEN);
        assert!(at(2700).spread < 1. && at(2700).text == 0.);
        assert_eq!(at(3000).spread, 0.);
        for ms in [0, 420, 3100] {
            assert_eq!(Motion::at(ms, false), Some(Motion::OPEN));
        }
        assert_eq!(Motion::at(3200, true), None);
        assert_eq!(Motion::at(3200, false), None);
    }

    #[test]
    fn type_is_centered_by_ink_even_with_unequal_font_bearings() {
        for dpi in [96, 120, 144, 168, 192] {
            let card = Card::new([0, 0, 900, 800], [0, 80, 840, 700], dpi, 90).unwrap();
            let (w, h) = (card.bounds.width as usize, card.bounds.height as usize);
            let mut text = vec![0; w * h];
            assert_eq!(card.center_text(&mut text), None);
            let left = card.text_insets().0 as usize;
            text[8 * w + left + 3] = 200;
            text[17 * w + left + 80] = 255;
            card.center_text(&mut text).unwrap();
            let a = text.iter().position(|&c| c == 200).unwrap();
            let b = text.iter().position(|&c| c == 255).unwrap();
            assert!((a / w + b / w + 1).abs_diff(h) <= 1);
            let mid = (a % w + b % w + 1) as f32;
            assert!((mid - w as f32 - 21. * card.scale).abs() <= 1.);
        }
    }

    #[test]
    fn both_ends_of_the_motion_meet_the_window_edge() {
        let work = [0, 0, 900, 600];
        let style = Style::light(Mark::Kept);
        for dpi in [96, 120, 168, 192] {
            for y in [0, 150] {
                let card = Card::new(work, [0, y, 820, 540], dpi, 80).unwrap();
                let (w, h) = (card.bounds.width as usize, card.bounds.height as usize);
                let text = vec![0; w * h];
                let mut pixels = vec![0; w * h];
                for ms in [30, 3170] {
                    card.draw(&style, Motion::at(ms, true).unwrap(), &text, &mut pixels);
                    let middle = |row: usize| pixels[row * w + w / 2] >> 24;
                    assert_eq!(middle(h / 2), 0);
                    assert_eq!(middle(if card.above { h - 1 } else { 0 }), 255);
                }
            }
        }
    }

    #[test]
    fn continuous_corners_leave_an_even_rim_and_contrast_disables_glass() {
        // 两条轮廓在对角线上的间距与直边一样，约 3 DIP。
        assert!(corner(2.26, 2.26, 9.8).abs() < 0.02);
        assert!(corner(1.38, 1.38, 6.).abs() < 0.02);
        let work = [0, 0, 800, 600];
        let card = Card::new(work, work, 96, 100).unwrap();
        let w = card.bounds.width as usize;
        let text = vec![0; w * card.bounds.height as usize];
        let mut pixels = vec![0; text.len()];
        for glass in [true, false] {
            let style = Style {
                glass,
                ..Style::light(Mark::Info)
            };
            card.draw(&style, Motion::OPEN, &text, &mut pixels);
            let at = |x: usize, y: usize| pixels[y * w + x];
            assert_eq!(at(70, 4) != 0, glass);
            assert_eq!(at(70, 12) >> 24 < 255, glass);
            assert_eq!(at(13, 10) != at(13, 23), glass);
        }
    }

    #[test]
    fn one_transparent_layer_has_distinct_marks_without_out_of_bounds_ink() {
        let card = Card::new([0, 0, 560, 520], [0, 32, 560, 390], 120, 172).unwrap();
        let n = (card.bounds.width * card.bounds.height) as usize;
        let mut pixels = vec![0; n];
        let text = vec![0; n];
        let mut versions = Vec::new();
        for mark in [Mark::Kept, Mark::Adjusted, Mark::Undone, Mark::Info] {
            for ms in [180, 510, 2300] {
                card.draw(
                    &Style::light(mark),
                    Motion::at(ms, true).unwrap(),
                    &text,
                    &mut pixels,
                );
                assert!(pixels.iter().all(|p| {
                    let [a, r, g, b] = p.to_be_bytes();
                    r.max(g).max(b) <= a
                }));
            }
            assert_eq!(pixels[0], 0);
            assert!(pixels.iter().any(|p| p >> 24 == 255));
            assert!(!versions.contains(&pixels));
            versions.push(pixels.clone());
        }
    }
}
