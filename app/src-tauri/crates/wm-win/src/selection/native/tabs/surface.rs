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
    // 字色只看自有画布的色块。阈值按本色板的两档亮度选取。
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

/// 圆角色块内的两道反射，左上亮、右下透出冷色暗边。中央保留原色和读数对比度。
fn glaze(fill: u32, inset: f32, x: f32, y: f32, lift: f32) -> u32 {
    let rim = (1.25 - inset).clamp(0., 1.);
    let slope = (1. - inset / 3.).clamp(0., 1.);
    let light = (1. - y * 1.3 - x * 0.4).clamp(0., 1.);
    let reflection = (1. - (x - 0.22).abs() * 2.8).max(0.);
    let glint = (1. - 2. * (inset - 0.9).abs()).max(0.);
    let shine = rim * (34. + 86. * lift) * (0.3 + light)
        + slope * (12. + lift * (64. + reflection * 66.)) * light
        + glint * lift * (light * 125. + (x * y).powi(3) * 200.);
    let shadow = (1. - light) * slope * (10. + 84. * lift);
    let base = over(OPAQUE | fill, 0x13243c, shadow as u32);
    over(base, 0xffffff, shine.min(255.) as u32) & !OPAQUE
}

pub(super) struct Surface<'a> {
    pub ribbon: &'a Ribbon,
    pub contrast: Option<Contrast>,
    pub private: &'a [bool],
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
        let scale = thick as f32 / 24.;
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
            // 高对比度斜纹可能与字同色。为读数留净空，最窄也保留两边的保护条纹。
            let clear = if masked && active && !r.line && self.contrast.is_some() {
                let columns = 3 + i32::from(i >= 9) + i32::from(r.blocks.len() >= 10);
                (digits.width * columns + 4 * r.unit).min(span.hi - span.lo - 4 * r.unit)
            } else {
                0
            };
            let lift = r.lift(span);
            let glass = self.contrast.is_none() && !r.line && !masked;
            for c in r.cross.lo..r.cross.hi {
                for a in span.lo..span.hi {
                    let stripe = masked
                        && (2 * a + 1 - span.lo - span.hi).abs() >= clear
                        && (a + c) / (r.unit * 4) % 2 == 0;
                    let mut rgb = if stripe { hatch } else { fill };
                    let d = r.inset(span, a, c);
                    if glass && d < scale * 3. {
                        let x = (a - span.lo) as f32 / (span.hi - span.lo) as f32;
                        let y = (c - r.cross.lo) as f32 / (r.cross.hi - r.cross.lo) as f32;
                        rgb = glaze(rgb, d / scale, x, y, lift);
                    }
                    let dst = &mut pixels[index(a, c)];
                    *dst = over(*dst, rgb, (255. * (d + 0.5).clamp(0., 1.)).round() as u32);
                }
            }
        }
        if r.line {
            return;
        }
        if r.selected.is_some() {
            self.label(digits, |a, c, coverage| {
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
        // 只在自有玻璃边缘合成白亮线和向内的暗边，外侧抗锯齿不改变可点击的轮廓。
        let z = depth / thick as f32;
        let bevel = d * 24. / thick as f32;
        let alpha = 206. - 36. * z;
        let mut glass = over(0, 0xfafbf9, (cover * alpha) as u32);
        let rim = (1. - (bevel - 1.5).abs()).max(0.);
        let shade = (1. - (bevel - 0.5).abs()).max(0.);
        glass = over(glass, 0x34434c, (cover * shade * 72.) as u32);
        over(glass, 0xffffff, (cover * rim * 224.) as u32)
    }

    fn label(&self, d: &Digits, mut put: impl FnMut(i32, i32, u32)) {
        let r = self.ribbon;
        let count = r.blocks.len() as i32;
        // 十位从空白卷入。个位和分母整组平移半个字宽，让 9 ↔ 10 也不横跳。
        let tens = (r.number - 9.).clamp(0., 1.);
        let columns = if count >= 10 { 4. } else { 3. } + tens;
        let width = columns * d.width as f32;
        // 只在展开超过一半的块内绘制一组读数。读数不会掠过浅缝或其他应用。
        let Some(&span) = r.blocks.iter().find(|&&s| r.lift(s) > 0.5) else {
            return;
        };
        let opacity = ((r.lift(span) - 0.5) * 4.).min(1.);
        let center2 = span.lo + span.hi;
        let left = ((center2 as f32 - width) * 0.5 + tens * d.width as f32).round() as i32;
        let top = (r.cross.lo + r.cross.hi - d.height + 1) / 2;
        let mut cell = |column: i32, row: i32| {
            for y in 0..d.height {
                let line = row + y;
                if line < 0 {
                    continue;
                }
                let glyph = if column == -1 {
                    1
                } else if column == 0 {
                    line / d.height % 10
                } else {
                    line / d.height
                };
                let offset = ((line % d.height * 11 + glyph) * d.width) as usize;
                for x in 0..d.width {
                    let alpha = d.masks[offset + x as usize];
                    if alpha == 0 {
                        continue;
                    }
                    let u = left + column * d.width + x;
                    let a = if r.edge.vertical() {
                        center2 - 1 - u
                    } else {
                        u
                    };
                    if r.inset(span, a, top + y) >= 0.5 {
                        put(a, top + y, (f32::from(alpha) * opacity).round() as u32);
                    }
                }
            }
        };
        if tens > 0. {
            // 十位只可能是 1，空白行不取 0 的字模。
            cell(-1, ((tens - 1.) * d.height as f32).round() as i32);
        }
        cell(0, (r.number * d.height as f32).round() as i32);
        cell(1, 10 * d.height);
        if count >= 10 {
            cell(2, d.height);
        }
        cell(if count < 10 { 2 } else { 3 }, count % 10 * d.height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_roll_uses_last_pixels_and_keeps_the_readout_inside_one_block() {
        use super::super::ribbon::Transition;

        for scale in [1., 1.25, 1.5, 2.] {
            let px = |n: i32| (n as f32 * scale + 0.5) as i32;
            let (length, thick) = (px(260), px(24));
            let (width, height) = (px(6), px(14));
            let digits = Digits {
                width,
                height,
                masks: (0..(width * height * 11))
                    .map(|i| (i % 255) as u8)
                    .collect(),
            };
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                let frame = |i| Ribbon::new(edge, false, length, thick, 11, Some(i));
                let draw = |ribbon: &Ribbon| {
                    let s = Surface {
                        ribbon,
                        contrast: None,
                        private: &[false; 11],
                    };
                    let mut pixels = vec![0; (length * thick) as usize];
                    let (w, h) = if edge.vertical() {
                        (thick, length)
                    } else {
                        (length, thick)
                    };
                    s.draw(&digits, &mut pixels, w, h);
                    s.label(&digits, |a, c, _| {
                        assert!(ribbon.blocks.iter().any(|&span| {
                            ribbon.lift(span) > 0.5
                                && (span.lo..span.hi).contains(&a)
                                && ribbon.inset(span, a, c) >= 0.
                        }));
                    });
                    pixels
                };
                let mut shown = frame(8);
                for (target, ms) in [(9, 140), (8, 85), (10, 145), (1, Transition::DURATION)] {
                    let tr = Transition {
                        start: 0,
                        from: shown,
                    };
                    let end = frame(target);
                    assert_eq!(draw(&tr.frame(&end, 0)), draw(&tr.from));
                    shown = tr.frame(&end, ms);
                    if ms == 140 {
                        assert!((9.0..10.0).contains(&shown.number));
                    }
                }
                assert_eq!(draw(&shown), draw(&frame(1)));
            }
        }
    }

    #[test]
    fn high_contrast_protection_stripes_stay_out_of_the_readout() {
        let ribbon = Ribbon::new(Edge::Top, false, 122, 24, 3, Some(1));
        let p = Contrast {
            paper: 0,
            ink: 0xffffff,
            active: 0xffff00,
            on_active: 0,
        };
        let mut pixels = vec![0; 122 * 24];
        let blank = Digits {
            width: 6,
            height: 14,
            masks: vec![0; 6 * 14 * 11],
        };
        Surface {
            ribbon: &ribbon,
            private: &[false, true, false],
            contrast: Some(p),
        }
        .draw(&blank, &mut pixels, 122, 24);
        let span = ribbon.blocks[1];
        let pixel = |x: i32| pixels[(12 * 122 + x) as usize];
        assert!((span.mid() - 8..span.mid() + 9).all(|x| pixel(x) == OPAQUE | p.active));
        assert!((span.lo..span.mid() - 9).any(|x| pixel(x) == OPAQUE | p.on_active));
    }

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
