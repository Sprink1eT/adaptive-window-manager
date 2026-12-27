//! 只读本次绘制中控件下方的颜色。玻璃只给选中项和浮动工具，文字留在实色面上。
use super::*;

// 有符号内距与外法线。直边向内偏移后，圆角半径减去同样的内距，保持同心。
pub(super) fn edge([x, y, w, h]: Box4, r: f32, i: i32, j: i32) -> [f32; 3] {
    // 奇数物理像素（如 125% 缩放下的圆框）可能传入略大于半边的半径，先钳位避免角部挤扁。
    let r = r.min(w.min(h) as f32 * 0.5).max(0.);
    let u = (i - x) as f32 + 0.5 - w as f32 * 0.5;
    let v = (j - y) as f32 + 0.5 - h as f32 * 0.5;
    let a = u.abs() - w as f32 * 0.5 + r;
    let b = v.abs() - h as f32 * 0.5 + r;
    if a > 0. && b > 0. {
        let length = (a * a + b * b).sqrt();
        [r - length, a / length * u.signum(), b / length * v.signum()]
    } else if a > b {
        [r - a, u.signum(), 0.]
    } else {
        [r - b, 0., v.signum()]
    }
}

impl Surface {
    pub fn shade(&mut self, rect: Box4, radius: i32, spread: i32, opacity: f32) {
        if rect[2] <= 0 || rect[3] <= 0 || opacity <= 0. {
            return;
        }
        let [x, y, w, h] = inset(rect, -spread);
        for j in y.max(0)..(y + h).min(self.height) {
            for i in x.max(0)..(x + w).min(self.width) {
                let d = edge(rect, radius as f32, i, j)[0];
                let v = (1. + d / spread.max(1) as f32).clamp(0., 1.);
                let p = &mut self.pixels[(j * self.width + i) as usize];
                *p = blend(*p, 0x123d42, v * v * opacity);
            }
        }
    }

    // 只覆盖几何边界，焦点线不抹去玻璃下的局部颜色。
    pub fn outline(&mut self, rect: Box4, radius: i32, width: f32, ink: Color) {
        let [x, y, w, h] = rect;
        if w <= 0 || h <= 0 || width <= 0. {
            return;
        }
        for j in y.max(0)..(y + h).min(self.height) {
            for i in x.max(0)..(x + w).min(self.width) {
                let d = edge(rect, radius as f32, i, j)[0];
                let p = &mut self.pixels[(j * self.width + i) as usize];
                *p = blend(*p, ink, (d + 0.5).min(width + 0.5 - d));
            }
        }
    }

    pub fn glass(&mut self, rect: Box4, radius: i32, tint: Color, opacity: f32) {
        self.glass_fade(rect, radius, tint, opacity, 1.);
    }

    pub fn glass_fade(
        &mut self,
        rect: Box4,
        radius: i32,
        tint: Color,
        opacity: f32,
        strength: f32,
    ) {
        if strength <= 0. {
            return;
        }
        let [x, y, w, h] = rect;
        if w < 2 || h < 2 || x < 0 || y < 0 || x + w > self.width || y + h > self.height {
            return;
        }
        let mut under = Vec::with_capacity((w * h) as usize);
        for j in y..y + h {
            under.extend_from_slice(&self.pixels[(j * self.width + x) as usize..][..w as usize]);
        }
        let r = radius.min(w / 2).min(h / 2).max(1) as f32;
        let rim = (0.11 * r).max(0.8);
        for j in 0..h {
            for i in 0..w {
                let [d, nx, ny] = edge(rect, r, x + i, y + j);
                if d < -0.5 {
                    continue;
                }
                let edge = (1. - d / r).clamp(0., 1.);
                let bend = r * 0.58 * edge * edge;
                let sx = ((i as f32 - nx * bend).round() as i32).clamp(0, w - 1);
                let sy = ((j as f32 - ny * bend).round() as i32).clamp(0, h - 1);
                let sample = under[(sy * w + sx) as usize];
                let light = (-nx * 0.26 - ny * 0.38 + 0.5).clamp(0., 1.);
                let shine = (1. - d / (rim * 1.55)).max(0.);
                let shadow = (1. - ((d - rim * 1.6) / (rim * 1.9)).abs()).max(0.);
                let mut color = blend(sample, tint, opacity);
                color = blend(color, 0x164249, shadow * 0.13 * (1. - light));
                color = blend(
                    color,
                    0xffffff,
                    (0.045 + 0.09 * light) * edge + shine * (0.4 + 0.56 * light),
                );
                let p = &mut self.pixels[((j + y) * self.width + x + i) as usize];
                *p = blend(*p, color, (d + 0.5).clamp(0., 1.) * strength);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rim_refracts_local_pixels_and_does_not_bleed() {
        let mut s = Surface::new(64, 48, 0xffffff);
        s.solid([8, 5, 4, 38], 0, 0x007773);
        let before = s.pixels.clone();
        s.glass([4, 4, 56, 40], 12, 0xffffff, 0.1);
        assert_ne!(s.pixels[24 * 64 + 5], before[24 * 64 + 5]);
        assert_eq!(s.pixels[24 * 64 + 3], before[24 * 64 + 3]);
        assert_eq!(s.pixels[24 * 64 + 32], 0xffffff);
        assert_eq!(s.pixels[4 * 64 + 4], before[4 * 64 + 4]);
    }

    #[test]
    fn oversized_radius_stays_circular_on_odd_pixel_sizes_and_empty_shade_is_noop() {
        // 125% 缩放下 16 DIP 图标对应 19×19 物理像素，半径 10 超过半边 9.5 时仍应保持正圆对称。
        let mut s = Surface::new(19, 19, 0xffffff);
        s.outline([0, 0, 19, 19], 10, 1.875, 0x06655d);
        assert_eq!(s.pixels[9], 0x06655d);
        assert_eq!(s.pixels[9 * 19], 0x06655d);
        assert_eq!(s.pixels[9 * 19 + 9], 0xffffff);
        for j in 0..19 {
            for i in 0..19 {
                assert_eq!(s.pixels[j * 19 + i], s.pixels[i * 19 + j]);
                assert_eq!(s.pixels[j * 19 + i], s.pixels[j * 19 + (18 - i)]);
            }
        }
        let mut empty = Surface::new(16, 16, 0xffffff);
        empty.shade([4, 4, 0, 8], 4, 4, 0.2);
        assert!(empty.pixels.iter().all(|&p| p == 0xffffff));
    }
}
