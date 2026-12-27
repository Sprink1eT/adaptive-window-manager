//! 只画面板自己的底板和图标。32 位顶向下的像素按 0xRRGGBB 排列，不读取屏幕。
mod material;
mod palette;
mod scene;
pub(super) use material::Feedback;
pub(super) use palette::{Palette, LIGHT};

pub(super) type Color = u32;
pub(super) type Box4 = [i32; 4];

pub(super) fn blend(a: Color, b: Color, t: f32) -> Color {
    let t = (t.clamp(0., 1.) * 256.).round() as u32;
    let channel = |mask| ((a & mask) * (256 - t) + (b & mask) * t) >> 8 & mask;
    channel(0xff00ff) | channel(0xff00)
}

pub(super) struct Surface {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
}

impl Surface {
    pub fn new(width: i32, height: i32, color: Color) -> Self {
        Self {
            pixels: vec![color; (width * height) as usize],
            width,
            height,
        }
    }

    // 与窗沿贴签相同的连续圆角。中段逐行填色，只在弯角处算覆盖率。
    pub fn solid(&mut self, [x, y, w, h]: Box4, radius: i32, color: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = radius.min(w / 2).min(h / 2).max(0);
        let bound = |i: i32| i.clamp(0, self.width) as usize;
        for j in y.max(0)..(y + h).min(self.height) {
            let row = &mut self.pixels[(j * self.width) as usize..][..self.width as usize];
            let dy = (r - (j - y).min(y + h - j - 1)) as f32 - 0.5;
            if dy < 0. {
                row[bound(x)..bound(x + w)].fill(color);
                continue;
            }
            row[bound(x + r)..bound(x + w - r)].fill(color);
            let power = dy.powf(2.64);
            for i in 0..r {
                let dx = (r - i) as f32 - 0.5;
                let coverage = r as f32 + 0.5 - (dx.powf(2.64) + power).powf(1. / 2.64);
                if coverage > 0. {
                    for k in [x + i, x + w - 1 - i] {
                        if let Some(p) = row.get_mut(k as usize) {
                            *p = blend(*p, color, coverage);
                        }
                    }
                }
            }
        }
    }

    pub fn frame(&mut self, rect: Box4, radius: i32, edge: Color, thickness: i32, fill: Color) {
        self.solid(rect, radius, edge);
        self.solid(inset(rect, thickness), radius - thickness, fill);
    }

    // 笔画端点用 24 × 24 坐标，线段相接处只混合一次。轻勾沿用 signal.rs 的落笔。
    pub fn mark(&mut self, [x, y, w, h]: Box4, glyph: Mark, color: Color) {
        let strokes: &[[f32; 4]] = match glyph {
            Mark::Check => &[[4.65, 12.5, 9.5, 17.2], [9.5, 17.2, 19.35, 6.8]],
            Mark::Close => &[[5., 5., 19., 19.], [5., 19., 19., 5.]],
            Mark::Add => &[[4., 12., 20., 12.], [12., 4., 12., 20.]],
            Mark::Pause => &[[8., 5., 8., 19.], [16., 5., 16., 19.]],
            Mark::Play => &[[7., 4., 19., 12.], [19., 12., 7., 20.], [7., 20., 7., 4.]],
            Mark::Back => &[[4., 12., 20., 12.], [4., 12., 11., 5.], [4., 12., 11., 19.]],
            Mark::Clock => &[[12., 5., 12., 12.], [12., 12., 17., 15.]],
            Mark::Down => &[
                [12., 4., 12., 14.],
                [7., 10., 12., 15.],
                [12., 15., 17., 10.],
                [4., 15., 4., 19.],
                [4., 19., 20., 19.],
                [20., 19., 20., 15.],
            ],
            Mark::Exit => &[
                [10., 4., 4., 4.],
                [4., 4., 4., 20.],
                [4., 20., 10., 20.],
                [10., 12., 21., 12.],
                [16., 7., 21., 12.],
                [21., 12., 16., 17.],
            ],
            Mark::Expand => &[
                [5., 13., 5., 19.],
                [5., 19., 11., 19.],
                [5., 19., 11., 13.],
                [13., 5., 19., 5.],
                [19., 5., 19., 11.],
                [19., 5., 13., 11.],
            ],
            Mark::Fit => &[
                [4., 9., 4., 4.],
                [4., 4., 9., 4.],
                [15., 4., 20., 4.],
                [20., 4., 20., 9.],
                [20., 15., 20., 20.],
                [20., 20., 15., 20.],
                [9., 20., 4., 20.],
                [4., 20., 4., 15.],
            ],
            Mark::Minus => &[[5., 12., 19., 12.]],
            Mark::Stack => &[
                [3., 4., 17., 4.],
                [3., 4., 3., 15.],
                [3., 15., 7., 15.],
                [17., 4., 17., 8.],
                [7., 8., 21., 8.],
                [21., 8., 21., 20.],
                [21., 20., 7., 20.],
                [7., 20., 7., 8.],
            ],
            Mark::Window => &[
                [3., 5., 21., 5.],
                [21., 5., 21., 19.],
                [21., 19., 3., 19.],
                [3., 19., 3., 5.],
                [3., 9., 21., 9.],
            ],
            Mark::Keys => &[
                [3., 5., 21., 5.],
                [21., 5., 21., 19.],
                [21., 19., 3., 19.],
                [3., 19., 3., 5.],
                [7., 10., 7., 10.1],
                [12., 10., 12., 10.1],
                [17., 10., 17., 10.1],
                [8., 15., 16., 15.],
            ],
        };
        let scale = w.min(h) as f32 / 24.;
        let weight = match glyph {
            Mark::Check | Mark::Pause => 1.425,
            _ => 0.98,
        };
        for j in y.max(0)..(y + h).min(self.height) {
            for i in x.max(0)..(x + w).min(self.width) {
                let u = (i as f32 - x as f32 + 0.5) / scale;
                let v = (j as f32 - y as f32 + 0.5) / scale;
                let mut dist = f32::MAX;
                for &[a, b, c, d] in strokes {
                    let (dx, dy) = (c - a, d - b);
                    let t = (((u - a) * dx + (v - b) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                    dist = dist.min((u - a - t * dx).powi(2) + (v - b - t * dy).powi(2));
                }
                let pixel = &mut self.pixels[(j * self.width + i) as usize];
                *pixel = blend(*pixel, color, (weight - dist.sqrt()) * scale + 0.5);
            }
        }
    }
}

pub(super) enum Mark {
    Check,
    Add,
    Close,
    Pause,
    Play,
    Back,
    Clock,
    Down,
    Exit,
    Fit,
    Expand,
    Minus,
    Window,
    Stack,
    Keys,
}

pub(super) fn inset([x, y, w, h]: Box4, n: i32) -> Box4 {
    [x + n, y + n, w - 2 * n, h - 2 * n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_coverage_matches_on_odd_pixel_boundaries() {
        let mut edge = Surface::new(101, 43, 0);
        edge.frame([0, 0, 101, 43], 11, 0xffffff, 2, 0x19805f);
        assert_eq!(edge.pixels[0], 0);
        assert_eq!(edge.pixels[50], 0xffffff);
        assert_eq!(edge.pixels[252], 0x19805f);
        for row in edge.pixels.chunks(101) {
            assert!(row.iter().eq(row.iter().rev()));
        }
    }
}
