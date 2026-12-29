//! 只在自己的内存画布合成预乘 BGRA。应用色仅来自已核实的静态程序图标。
use super::icon::Icon;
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

const NEUTRAL: u32 = 0x657183;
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

/// 在预乘底色上覆盖一个实色。边缘透明度在这里合成一次，保持圆角干净。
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
    pub icons: &'a [Option<Icon>],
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
            let icon = self.icon(i);
            let (fill, hatch) = if let Some(p) = self.contrast {
                if active {
                    (p.active, p.on_active)
                } else {
                    (p.ink, p.paper)
                }
            } else if masked {
                (0xcac8c0, 0xb6b2aa)
            } else if let Some(icon) = icon {
                let [b, g, red, _] = icon.accent.to_le_bytes();
                let base = if b.min(g).min(red) > 210 {
                    0x364153
                } else {
                    0xfafafa
                };
                let tint = if r.line {
                    255
                } else {
                    31 + (28. * r.lift(span)) as u32
                };
                (over(OPAQUE | base, icon.accent, tint) & !OPAQUE, 0)
            } else {
                // 失效、未就绪和无图标都只用中性占位，绝不沿用上一位成员的颜色。
                (
                    over(
                        OPAQUE | NEUTRAL,
                        0xfafafa,
                        (145. * (1. - r.lift(span))) as u32,
                    ) & !OPAQUE,
                    0,
                )
            };
            // 高对比度斜纹可能与字同色。为读数留净空，最窄也保留两边的保护条纹。
            let clear = if masked && active && !r.line && self.contrast.is_some() {
                let columns = 3 + i32::from(i >= 9) + i32::from(r.blocks.len() >= 10);
                (digits.width * columns + 4 * r.unit).min(span.hi - span.lo - 4 * r.unit)
            } else {
                0
            };
            for c in r.cross.lo..r.cross.hi {
                for a in span.lo..span.hi {
                    let stripe = masked
                        && (2 * a + 1 - span.lo - span.hi).abs() >= clear
                        && (a + c) / (r.unit * 4) % 2 == 0;
                    let near_window = match r.edge {
                        Edge::Top | Edge::Left => c >= r.cross.hi - r.unit,
                        Edge::Bottom | Edge::Right => c < r.cross.lo + r.unit,
                    };
                    let rgb = if stripe {
                        hatch
                    } else if near_window {
                        icon.map_or(fill, |icon| icon.accent)
                    } else {
                        fill
                    };
                    let dst = &mut pixels[index(a, c)];
                    *dst = over(*dst, rgb, (255. * r.coverage(span, a, c)).round() as u32);
                }
            }
            if let Some((icon, start, _)) = self.badge(i, digits) {
                let top = (r.cross.lo + r.cross.hi - icon.side) / 2;
                for y in 0..icon.side {
                    for x in 0..icon.side {
                        let (a, c) = if r.edge.vertical() {
                            (start + y, top + x)
                        } else {
                            (start + x, top + y)
                        };
                        if r.inset(span, a, c) < 0.5 {
                            continue;
                        }
                        let p = icon.rgba[(y * icon.side + x) as usize];
                        let dst = &mut pixels[index(a, c)];
                        *dst = over(*dst, p & !OPAQUE, p >> 24);
                    }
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

    fn icon(&self, index: usize) -> Option<&Icon> {
        if self.private[index] || self.contrast.is_some() {
            return None;
        }
        self.icons.get(index)?.as_ref()
    }

    // 图标与滚动数字共享同一净空。过渡或十几扇窗挤满时，优先保留可读的序号。
    fn badge(&self, index: usize, d: &Digits) -> Option<(&Icon, i32, i32)> {
        let r = self.ribbon;
        let icon = self.icon(index)?;
        let span = r.blocks[index];
        let width = span.hi - span.lo;
        if r.line || width < icon.side || r.cross.hi - r.cross.lo < icon.side {
            return None;
        }
        let lift = r.lift(span);
        let total = if r.blocks.len() >= 10 { 5 } else { 3 };
        let gap = 2 * r.unit;
        let reserve = total * d.width + gap;
        if lift > 0.5 && width < reserve + icon.side {
            return None;
        }
        let shift = ((reserve as f32 * (lift * 2.).min(1.)).round() as i32).min(width - icon.side);
        let start = (span.lo + span.hi - icon.side - shift) / 2;
        Some((icon, start, icon.side + gap))
    }

    fn plate(&self, a: i32, c: i32, length: i32, thick: i32) -> u32 {
        let r = self.ribbon;
        // 贴住窗口的一边为直角，外侧只留细边。收起线没有底板。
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
        // 实色底板隔开桌面和色块，只有外圆角需要透明度。
        let line = r.unit as f32 + 0.5 - d;
        if line <= 0. {
            return OPAQUE | 0xfafafa;
        }
        let fill = over(OPAQUE | 0xfafafa, 0xc9cacc, (line.min(1.) * 255.) as u32);
        over(0, fill, (cover * 255.) as u32)
    }

    fn label(&self, d: &Digits, mut put: impl FnMut(i32, i32, u32)) {
        let r = self.ribbon;
        let count = r.blocks.len() as i32;
        // 十位从空白卷入。个位和分母整组平移半个字宽，让 9 ↔ 10 也不横跳。
        let tens = (r.number - 9.).clamp(0., 1.);
        let columns = if count >= 10 { 4. } else { 3. } + tens;
        let width = columns * d.width as f32;
        // 只在展开超过一半的块内绘制一组读数。读数不会掠过浅缝或其他应用。
        let Some((index, &span)) = r.blocks.iter().enumerate().find(|&(_, &s)| r.lift(s) > 0.5)
        else {
            return;
        };
        let opacity = ((r.lift(span) - 0.5) * 4.).min(1.);
        let center2 = span.lo + span.hi + self.badge(index, d).map_or(0, |(_, _, delta)| delta);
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
    fn similar_icons_stay_upright_and_do_not_cover_digits_or_protected_members() {
        let make = |blue: u32, white: usize| {
            let mut rgba = vec![OPAQUE | blue; 14 * 14];
            rgba[0] = 0;
            rgba[white] = 0xffffffff;
            Some(Icon {
                side: 14,
                accent: blue,
                rgba,
            })
        };
        let icons = [make(0x3366cc, 4 * 14 + 6), make(0x3366cd, 6 * 14 + 4), None];
        let digits = Digits {
            width: 6,
            height: 14,
            masks: vec![255; 6 * 14 * 11],
        };
        for edge in [Edge::Top, Edge::Bottom, Edge::Right, Edge::Left] {
            let ribbon = Ribbon::new(edge, false, 208, 24, 3, Some(0));
            let (w, h) = if edge.vertical() {
                (24, 208)
            } else {
                (208, 24)
            };
            let draw = |icons: &[Option<Icon>], private: &[bool]| {
                let mut pixels = vec![0; (w * h) as usize];
                let surface = Surface {
                    ribbon: &ribbon,
                    contrast: None,
                    private,
                    icons,
                };
                surface.draw(&digits, &mut pixels, w, h);
                pixels
            };
            let visible = draw(&icons, &[false; 3]);
            let pixel = |start, x, y| {
                let (x, y) = if edge.vertical() {
                    (5 + x, start + y)
                } else {
                    (start + x, 5 + y)
                };
                visible[(y * w + x) as usize]
            };
            let first = ribbon.blocks[0].mid() - 17;
            let second = (ribbon.blocks[1].lo + ribbon.blocks[1].hi - 14) / 2;
            assert_eq!(pixel(first, 6, 4), 0xffffffff);
            assert_eq!(pixel(first, 4, 6), 0xff3366cc);
            assert_eq!(pixel(second, 6, 4), 0xff3366cd);
            assert_eq!(pixel(second, 4, 6), 0xffffffff);
            assert_eq!(pixel(first, 0, 0), over(OPAQUE | 0xfafafa, 0x3366cc, 59));
            let counter = if edge.vertical() {
                pixel(first, 6, 19)
            } else {
                pixel(first, 19, 6)
            };
            assert_eq!(counter, OPAQUE | INK);
            assert_eq!(
                draw(&icons, &[true, true, false]),
                draw(&[], &[true, true, false])
            );
        }
    }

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
                        icons: &[],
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
            icons: &[],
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
        for swatch in [NEUTRAL, 0xfafafa, 0xcac8c0, 0x364153] {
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
