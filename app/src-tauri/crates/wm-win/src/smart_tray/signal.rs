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
    // 贴签短，面板保留完整说明。调整数值与失败原因在两处都显示。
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
    // 同 Signal.tsx 的 24 × 24 笔画坐标。保持只说明本次不动，仍需配合原因文字。
    fn ink(self, x: f32, y: f32, time: f32, scale: f32) -> f32 {
        let line = |a: f32, b: f32, c: f32, d: f32, progress: f32| {
            let (u, v) = (c - a, d - b);
            let t =
                (((x - a) * u + (y - b) * v) / (u * u + v * v)).clamp(0., progress.clamp(0., 1.));
            let (dx, dy) = (x - a - t * u, y - b - t * v);
            (dx * dx + dy * dy).sqrt()
        };
        let distance = match self {
            Self::Kept => line(4.65, 12.1, 9.5, 16.8, time * 3.).min(if time > 1. / 3. {
                line(9.5, 16.8, 19.35, 6.4, (time * 3. - 1.) / 2.)
            } else {
                f32::MAX
            }),
            Self::Adjusted => line(3., 12., 21., 12., 1.)
                .min(line(3., 12., 7.6, 7.35, time))
                .min(line(3., 12., 7.6, 16.65, time))
                .min(line(21., 12., 16.4, 7.35, time))
                .min(line(21., 12., 16.4, 16.65, time)),
            Self::Undone => {
                let corner = if x >= 14. && y <= 15. {
                    (((x - 14.).powi(2) + (y - 15.).powi(2)).sqrt() - 5.).abs()
                } else {
                    f32::MAX
                };
                corner
                    .min(line(4., 10., 9., 5., time))
                    .min(line(4., 10., 9., 15., time))
                    .min(line(4., 10., 14., 10., 1.))
                    .min(line(19., 15., 19., 18., 1.))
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

#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub bounds: Rect,
    scale: f32,
    above: bool,
    center: f32,
}

impl Card {
    // 外侧 5 DIP 留给阴影。只在同一块画布里展开，不逐帧移动 HWND。
    pub fn new(work: [i32; 4], frame: [i32; 4], dpi: u32, text_width: i32) -> Option<Self> {
        let [left, top, right, bottom] = work;
        let [x, y, end, _] = frame;
        let scale = dpi as f32 / 96.;
        let px = |v: f32| (v * scale).round() as i32;
        // 分别取整，175% 缩放时 (34+13) 的取整比两侧之和少一像素，会误截末字。
        let width = text_width
            .checked_add(px(34.) + px(13.))?
            .max(px(72.))
            .min(right.checked_sub(left)?);
        let height = px(34.);
        if width < px(72.) || bottom.checked_sub(top)? < height {
            return None;
        }
        let center = i32::midpoint(x, end);
        let x = center.saturating_sub(width / 2).clamp(left, right - width);
        let outside = y.checked_sub(height).filter(|&ty| ty >= top);
        let y = outside.unwrap_or(y).clamp(top, bottom - height);
        Some(Self {
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            scale,
            above: outside.is_some(),
            center: (i64::from(center) - i64::from(x)) as f32 / scale,
        })
    }

    pub fn text_insets(self) -> (i32, i32) {
        // 5 阴影 + 3 内边 + 18 色块 + 8 字距，文字右侧同样留 8。
        (
            (34. * self.scale).round() as i32,
            (13. * self.scale).round() as i32,
        )
    }

    // 灰度字形由 GDI 只绘制一次。分层窗按 BGRA 预乘透明度，圆角和笔画各留一像素抗锯齿。
    pub fn draw(self, style: &Style, motion: Motion, text: &[u8], pixels: &mut [u32]) {
        let scale = self.scale;
        let canvas = self.bounds.width as f32 / scale;
        let width = 24. + (canvas - 34.) * motion.spread;
        let left = (self.center - width * 0.5).clamp(5., (canvas - width - 5.).max(5.));
        let top = 5. + (1. - motion.visibility) * if self.above { 13. } else { -13. };
        let mask = |d: f32| (0.5 - d * scale).clamp(0., 1.);
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let x = ((i % self.bounds.width as usize) as f32 + 0.5) / scale - left;
            if x < -5. || x > width + 5. {
                *pixel = 0;
                continue;
            }
            let y = ((i / self.bounds.width as usize) as f32 + 0.5) / scale - top;
            let dx = (8. - x.min(width - x)).max(0.);
            let dy = (8. - y.min(24. - y)).max(0.);
            let d = (dx * dx + dy * dy).sqrt() - 8.;
            let plate = mask(d);
            let shade = 0.14 * (1. - plate) * (1. - d / 5.).clamp(0., 1.).powi(2);
            if plate + shade == 0. {
                *pixel = 0;
                continue;
            }
            let mut rgb = blend(style.edge, style.paper, mask(d + 1. / scale));
            if x <= 22. {
                // 内圆角半径 5，圆心与外圆角一致。
                let dx = (8. - x.min(24. - x)).max(0.);
                let chip = mask((dx * dx + dy * dy).sqrt() - 5.);
                if chip > 0. {
                    let stroke =
                        style
                            .mark
                            .ink((x - 3.) / 0.75, (y - 3.) / 0.75, motion.pen, scale);
                    rgb = blend(rgb, blend(style.chip, style.stroke, stroke), chip);
                }
            } else if x < width - 4. {
                rgb = blend(rgb, style.text, text[i] as f32 / 255. * motion.text);
            }
            let [r, g, b] = rgb.map(|value| (value * plate).round() as u8);
            *pixel = u32::from_be_bytes([((plate + shade) * 255.).round() as u8, r, g, b]);
        }
    }
}

pub type Rgb = [f32; 3];

fn blend(from: Rgb, to: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
}

pub struct Style {
    pub mark: Mark,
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
    spread: f32,
    text: f32,
    pen: f32,
}

impl Motion {
    pub const OPEN: Self = Self {
        visibility: 1.,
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
        Some(Self {
            visibility: ease(t(0., 295.)) * (1. - t(2870., 330.).powi(3)),
            pen: ease(t(100., 315.)),
            spread: ease(t(305., 270.)) * (1. - ease(t(2570., 300.))),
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
    fn visible_frame_anchors_the_signal_even_on_scaled_negative_screens() {
        for dpi in [96, 120, 144, 168, 192, 216] {
            let work = [-2048, 0, 0, 1080];
            let card = Card::new(work, [-1710, 150, -410, 720], dpi, 321).unwrap();
            let b = card.bounds;
            assert_eq!(b.x + b.width / 2, -1060);
            assert_eq!(b.y + b.height, 150);
            let (left, right) = card.text_insets();
            assert_eq!(b.width - left - right, 321);
            let top = Card::new(work, [-180, 1, 0, 750], dpi, 321).unwrap();
            assert!(!top.above);
            assert_eq!(top.bounds.y, 1);
            assert_eq!(top.bounds.x + top.bounds.width, 0);
        }
        let narrow = [0, 0, 155, 270];
        let card = Card::new(narrow, narrow, 192, 300).unwrap();
        assert_eq!(card.bounds.width, 155);
        assert!(Card::new(narrow, narrow, 240, 300).is_none());
    }

    #[test]
    fn one_stroke_then_words_and_a_quiet_exit() {
        let at = |ms| Motion::at(ms, true).unwrap();
        assert_eq!(at(0).visibility, 0.);
        assert!(at(250).pen > 0. && at(250).spread == 0.);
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
    fn one_transparent_layer_has_distinct_marks_without_out_of_bounds_ink() {
        let card = Card::new([0, 0, 360, 520], [170, 32, 360, 390], 120, 172).unwrap();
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
