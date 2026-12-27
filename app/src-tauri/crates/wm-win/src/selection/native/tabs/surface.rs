//! 只在自己的内存画布合成预乘 BGRA。成员色取自原型的固定色板，不从外部窗口取样。
use super::ribbon::{Edge, Ribbon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Contrast {
    pub paper: u32,
    pub ink: u32,
    pub active: u32,
    pub on_active: u32,
}

#[derive(Default)]
pub(super) struct Digits {
    pub width: i32,
    pub height: i32,
    /// 十个等宽数字和斜线的灰度字模，横向排成一行。
    pub masks: Vec<u8>,
}

const SWATCHES: [u32; 16] = [
    0x4687d8, 0x009e9f, 0xac7d00, 0xc95e91, 0x389d58, 0xcd605a, 0x8561c4, 0x17799b, 0xcd8947,
    0x3968af, 0x4aa295, 0x9b5b76, 0x526995, 0xbc6476, 0x619051, 0x7f735b,
];
const INK: u32 = 0x141518;
const PAPER: u32 = 0xfdfcf9;
const OPAQUE: u32 = 0xff000000;

fn ink(background: u32) -> u32 {
    // 用自有画布底色逐像素选墨，滑过浅色缝隙时白字转暗。阈值按本色板的两档亮度选取。
    let [b, g, r, _] = background.to_le_bytes().map(u32::from);
    if 54 * r + 183 * g + 19 * b < 118 * 256 {
        PAPER
    } else {
        INK
    }
}

/// 在预乘底色上覆盖一个实色。边缘透明度在这里合成一次，保持玻璃外角干净。
fn over(base: u32, rgb: u32, alpha: u32) -> u32 {
    if alpha == 255 {
        return OPAQUE | rgb;
    }
    let bg = base.to_le_bytes();
    let fg = (OPAQUE | rgb).to_le_bytes();
    u32::from_le_bytes(std::array::from_fn(|i| {
        ((bg[i] as u32 * (255 - alpha) + fg[i] as u32 * alpha + 127) / 255) as u8
    }))
}

pub(super) struct Surface<'a> {
    pub ribbon: &'a Ribbon,
    pub contrast: Option<Contrast>,
    pub private: &'a [bool],
    pub previous: Option<usize>,
    pub progress: f32,
}
impl Surface<'_> {
    pub fn draw(&self, digits: &Digits, pixels: &mut [u32], width: i32, height: i32) {
        let r = self.ribbon;
        let (length, thick) = if r.edge.vertical() {
            (height, width)
        } else {
            (width, height)
        };
        let index = |a: i32, c: i32| {
            if r.edge.vertical() {
                (a * width + c) as usize
            } else {
                (c * width + a) as usize
            }
        };
        for c in 0..thick {
            for a in 0..length {
                pixels[index(a, c)] = self.plate(a, c, length, thick);
            }
        }
        for (i, &span) in r.blocks.iter().enumerate() {
            let active = Some(i) == r.selected;
            let masked = self.private[i];
            let (fill, hatch) = if let Some(p) = self.contrast {
                if active {
                    (p.active, p.on_active)
                } else {
                    (p.ink, p.paper)
                }
            } else if masked {
                (0xcac8c0, 0xb6b2aa)
            } else {
                (SWATCHES[i], 0)
            };
            for c in r.cross.lo..r.cross.hi {
                for a in span.lo..span.hi {
                    let stripe = masked && (a + c) / (r.unit * 4) % 2 == 0;
                    let mut rgb = if stripe { hatch } else { fill };
                    if self.contrast.is_none() && !r.line && c - r.cross.lo < r.unit {
                        rgb = over(rgb, 0xffffff, 40) & !OPAQUE;
                    }
                    let dst = &mut pixels[index(a, c)];
                    *dst = over(*dst, rgb, (255. * r.coverage(span, a, c)).round() as u32);
                }
            }
        }
        if r.line {
            return;
        }
        if let Some(active) = r.selected {
            self.label(digits, active, |a, c, coverage| {
                let dst = &mut pixels[index(a, c)];
                if let Some(p) = self.contrast {
                    *dst = over(OPAQUE | p.active, p.on_active, coverage);
                } else {
                    *dst = over(*dst, ink(*dst), coverage);
                }
            });
        }
        if let Some(m) = r.menu {
            let color = self.contrast.map_or(0x666560, |p| p.ink);
            let unit = (m.hi - m.lo) as f32 / 16.;
            for n in -1..=1 {
                let middle = m.mid() as f32 + 4. * unit * n as f32;
                for c in r.cross.lo..r.cross.hi {
                    for a in m.lo..m.hi {
                        let x = a as f32 + 0.5 - middle;
                        let y = c as f32 + 0.5 - thick as f32 * 0.5;
                        let opacity = (unit + 0.5 - (x * x + y * y).sqrt()).clamp(0., 1.);
                        if opacity > 0. {
                            let dst = &mut pixels[index(a, c)];
                            *dst = over(*dst, color, (255. * opacity).round() as u32);
                        }
                    }
                }
            }
        }
    }

    fn plate(&self, a: i32, c: i32, length: i32, thick: i32) -> u32 {
        let r = self.ribbon;
        // 贴住窗口的一边为直角，另一边有向内一像素的反光。收起线没有底板。
        if r.line {
            // ULW 的全透明像素会透传点击。块间的细缝也只负责悬停，不把点击漏给下方窗口。
            return 0x01000000;
        }
        let edge = (a.min(length - 1 - a)) as f32 + 0.5;
        let depth = match r.edge {
            Edge::Top | Edge::Left => c,
            Edge::Bottom | Edge::Right => thick - 1 - c,
        } as f32
            + 0.5;
        let radius = thick as f32 / 3.;
        let d = if edge < radius && depth < radius {
            radius - ((radius - edge).powi(2) + (radius - depth).powi(2)).sqrt()
        } else {
            edge.min(depth)
        };
        if d <= -0.5 {
            return 0;
        }
        let cover = (d + 0.5).min(1.);
        if let Some(p) = self.contrast {
            return over(
                0,
                if d < r.unit as f32 { p.ink } else { p.paper },
                (cover * 255.) as u32,
            );
        }
        let alpha = 236. - 30. * depth / thick as f32;
        let mut glass = over(0, 0xfbfaf7, (cover * alpha) as u32);
        if d < r.unit as f32 {
            glass = over(glass, 0x393a3c, (cover * 48.) as u32);
        } else if d < 2. * r.unit as f32 {
            glass = over(glass, 0xffffff, 210);
        }
        glass
    }

    fn label(&self, d: &Digits, active: usize, mut put: impl FnMut(i32, i32, u32)) {
        let r = self.ribbon;
        let readout = |i: usize| format!("{}/{}", i + 1, r.blocks.len());
        let current = readout(active);
        let previous = readout(self.previous.unwrap_or(active));
        let left = r.center - d.width * current.len() as i32 / 2;
        let top = r.cross.mid() - d.height / 2;
        let glyph = |b: u8| if b == b'/' { 10 } else { i32::from(b - b'0') };
        // 同原型，读数的中心随宽度滑动，只有发生变化的数字滚动，分母不跟着上下跳。
        for (k, b) in current.bytes().enumerate() {
            let to = glyph(b);
            let from = if previous.len() == current.len() {
                glyph(previous.as_bytes()[k])
            } else {
                to
            };
            let dy = (((to - from) * d.height) as f32 * self.progress).round() as i32;
            for y in 0..d.height {
                let row = from * d.height + dy + y;
                for x in 0..d.width {
                    let u = left + k as i32 * d.width + x;
                    let a = if r.edge.vertical() {
                        2 * r.center - 1 - u
                    } else {
                        u
                    };
                    let alpha =
                        d.masks[(((row % d.height) * 11 + row / d.height) * d.width + x) as usize];
                    put(a, top + y, u32::from(alpha));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_digits_stay_legible_over_swatch_and_gap() {
        assert_eq!(ink(over(0, 0xfbfaf7, 210)), INK);
        for swatch in SWATCHES {
            let light = |rgb: u32| {
                let [b, g, r, _] = rgb.to_le_bytes().map(|n| {
                    let x = f64::from(n) / 255.;
                    if x <= 0.04045 {
                        x / 12.92
                    } else {
                        ((x + 0.055) / 1.055).powf(2.4)
                    }
                });
                0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
            };
            let ratio = light(swatch) / light(ink(swatch));
            assert!(ratio.max(1. / ratio) >= 4.5);
        }
    }
}
