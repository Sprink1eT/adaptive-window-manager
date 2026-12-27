//! 高光随指针在本控件表面移动。只改变底材与边缘，文字、焦点环和命中区域保持稳定。
use super::{material::edge, *};

#[derive(Clone, Copy)]
pub struct Light {
    pub hover: f32,
    pub pressure: f32,
    pub point: [f32; 2],
}

impl Light {
    pub fn offset(self, unit: i32) -> i32 {
        (self.pressure * unit as f32).round() as i32
    }

    pub fn compressed(self, rect: Box4, unit: i32) -> Box4 {
        let n = self.offset(unit);
        let [x, y, w, h] = inset(rect, n);
        [x, y + n, w, h]
    }
}

impl Surface {
    pub fn sheen(&mut self, rect: Box4, radius: i32, light: Light, dark: bool) {
        let [x, y, w, h] = rect;
        if w <= 0 || h <= 0 {
            return;
        }
        let [u, v] = light.point;
        let r = radius.max(1) as f32;
        let down = light.pressure.max(0.);
        let spring = (-light.pressure * 12.).clamp(0., 1.);
        let amount = light.hover.max(down).max(spring * 0.38);
        if amount <= 0. {
            return;
        }
        let dx = (w as f32 * 0.53).min(h as f32 * 1.76).max(1.);
        let dy = h as f32 * 1.25;
        let cx = x as f32 + u * w as f32;
        let cy = y as f32 + v * h as f32;
        for j in y.max(0)..(y + h).min(self.height) {
            let row = ((j as f32 - cy) / dy).powi(2);
            for i in x.max(0)..(x + w).min(self.width) {
                let [d, nx, ny] = edge(rect, r, i, j);
                if d < -0.5 {
                    continue;
                }
                // 主反光在靠近指针的一侧，另一侧只留窄的折射暗带。
                let spot = (1. - row - ((i as f32 - cx) / dx).powi(2)).max(0.).powi(2);
                let facing =
                    (0.48 + nx * (u - 0.5) * 0.8 + ny * ((v - 0.5) * 0.72 - 0.22)).clamp(0., 1.);
                let rim = (1. - d / r).clamp(0., 1.).powi(2);
                let glint = spot * (1. - down * 0.45) * (1. + spring * 0.36);
                let p = &mut self.pixels[(j * self.width + i) as usize];
                let mut color = if dark {
                    // 把强反光留在边缘，限制深色按钮文字下方的最高亮度。
                    blend(*p, 0x89ebdf, (0.028 + glint * 0.13).min(0.16))
                } else {
                    blend(*p, 0x60b5ab, 0.055 + glint * 0.16)
                };
                color = blend(
                    color,
                    0x144946,
                    (if dark { 0.46 } else { 0.085 }) * down + rim * (1. - facing) * 0.21,
                );
                color = blend(
                    color,
                    0xffffff,
                    rim * (0.055 + 0.64 * glint) * (0.5 + facing),
                );
                *p = blend(*p, color, amount * (d + 0.5).clamp(0., 1.));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reflection_follows_pointer_without_repainting_the_focus_ring() {
        let render = |x, hover| {
            let mut s = Surface::new(180, 48, 0x06655d);
            s.sheen(
                [3, 3, 174, 42],
                7,
                Light {
                    hover,
                    pressure: 0.,
                    point: [x, 0.5],
                },
                true,
            );
            s.pixels
        };
        let a = render(0.2, 1.);
        let b = render(0.8, 1.);
        assert!(a[24 * 180 + 36] > b[24 * 180 + 36]);
        assert!(a[24 * 180 + 144] < b[24 * 180 + 144]);
        assert_eq!(a[36], 0x06655d);
        assert_eq!(a[3 * 180 + 3], 0x06655d);
        assert!(render(0.2, 0.).iter().all(|v| *v == 0x06655d));
    }

    #[test]
    fn peak_reflection_leaves_text_readable() {
        let luminance = |color: u32| {
            let linear = |shift: u32| {
                let c = ((color >> shift) & 255) as f32 / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            linear(16) * 0.2126 + linear(8) * 0.7152 + linear(0) * 0.0722
        };
        // 主按钮渐变最亮的一端、浅色预设的选中底板，光源正好在文字下面。
        for (background, ink, dark) in [
            (blend(0x06655d, 0xffffff, 0.055), 0xffffff, true),
            (0xe0f0ed, 0x06655d, false),
        ] {
            for pressure in [-0.08, 0., 0.5, 1.] {
                let mut s = Surface::new(48, 32, background);
                s.sheen(
                    [0, 0, 48, 32],
                    7,
                    Light {
                        hover: 1.,
                        pressure,
                        point: [0.5, 0.5],
                    },
                    dark,
                );
                let a = luminance(s.pixels[16 * 48 + 24]);
                let b = luminance(ink);
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
            }
        }
    }
}
