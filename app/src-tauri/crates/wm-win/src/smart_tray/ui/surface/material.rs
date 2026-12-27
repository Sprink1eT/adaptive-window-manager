//! 只在导航当前项预混一层强调色，其他控件直接画实色，不采样桌面和下层像素。
use super::*;

#[derive(Clone, Copy)]
pub struct Feedback {
    pub hover: f32,
    pub pressure: f32,
}

impl Feedback {
    pub fn offset(self, unit: i32) -> i32 {
        (self.pressure * unit as f32).round() as i32
    }

    pub fn compressed(self, rect: Box4, unit: i32) -> Box4 {
        let n = self.offset(unit);
        let [x, y, w, h] = inset(rect, n);
        [x, y + n, w, h]
    }

    pub fn fill(self, color: Color, primary: bool, dark: bool) -> Color {
        if dark && !primary {
            return blend(color, 0xffffff, self.hover * 0.05 + self.pressure * 0.025);
        }
        let hover = if primary {
            blend(color, 0xffffff, self.hover * 0.075)
        } else {
            blend(color, 0, self.hover * 0.035)
        };
        blend(hover, 0, self.pressure * if primary { 0.075 } else { 0.04 })
    }
}

impl Surface {
    // 焦点环独立于悬停和按压，中心保持原底色。
    pub fn outline(&mut self, rect: Box4, radius: i32, width: f32, ink: Color) {
        let [x, y, w, h] = rect;
        let r = radius as f32;
        for j in y.max(0)..(y + h).min(self.height) {
            let b = r - (j - y).min(y + h - 1 - j) as f32 - 0.5;
            for i in x.max(0)..(x + w).min(self.width) {
                let a = r - (i - x).min(x + w - 1 - i) as f32 - 0.5;
                let d = r - if a > 0. && b > 0. {
                    (a * a + b * b).sqrt()
                } else {
                    a.max(b)
                };
                if d < width + 0.5 && d > -0.5 {
                    let p = &mut self.pixels[(j * self.width + i) as usize];
                    *p = blend(*p, ink, (d + 0.5).min(width + 0.5 - d));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_and_press_leave_text_readable() {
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
        for p in [LIGHT, Palette::application(Some(0))] {
            for (background, ink, primary) in [
                (p.link, p.on, true),
                (p.selected(), p.link, false),
                (p.navigation(), p.link, false),
                (p.base, p.quiet, false),
                (p.paper, p.ink, false),
                (p.paper, p.quiet, false),
            ] {
                for (hover, pressure) in [(0., 0.), (1., -0.08), (1., 0.), (1., 0.5), (1., 1.)] {
                    let feedback = Feedback { hover, pressure };
                    let a = luminance(feedback.fill(background, primary, p.dark));
                    let b = luminance(ink);
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(contrast >= 4.5, "{background:x} {ink:x} {contrast}");
                }
            }
        }
    }
}
