//! 本地绘制的山湖底图与浮窗。折射只读取本次绘制的内存像素，不取屏幕或其他窗口的内容。
use super::*;

impl Surface {
    // 根据圆角边缘到像素中心的距离和法线向内折射。子控件和浮窗使用同一条高光曲线。
    pub fn glass(&mut self, [x, y, w, h]: Box4, radius: i32, tint: Color, opacity: f32) {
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
                let (u, v) = (
                    i as f32 + 0.5 - w as f32 * 0.5,
                    j as f32 + 0.5 - h as f32 * 0.5,
                );
                let a = u.abs() - w as f32 * 0.5 + r;
                let b = v.abs() - h as f32 * 0.5 + r;
                let length = (a.max(0.).powi(2) + b.max(0.).powi(2)).sqrt();
                let d = r - length - a.max(b).min(0.);
                if d < -0.5 {
                    continue;
                }
                let (nx, ny) = if length > 0. {
                    (
                        a.max(0.) / length * u.signum(),
                        b.max(0.) / length * v.signum(),
                    )
                } else if a > b {
                    (u.signum(), 0.)
                } else {
                    (0., v.signum())
                };
                let edge = (1. - d / r).clamp(0., 1.);
                let displacement = r * 0.63 * edge * edge;
                let sx = ((i as f32 - nx * displacement).round() as i32).clamp(0, w - 1);
                let sy = ((j as f32 - ny * displacement).round() as i32).clamp(0, h - 1);
                let sample = under[(sy * w + sx) as usize];
                let mut color = blend(sample, tint, opacity);
                let highlight = ((-nx - ny) * 0.35 + 0.5).clamp(0., 1.);
                let shine = (1. - d / (rim * 1.55)).max(0.);
                let shadow = (1. - ((d - rim * 2.) / (rim * 2.)).abs()).max(0.);
                color = blend(color, 0x113d45, shadow * 0.27 * (1. - highlight));
                color = blend(
                    color,
                    0xffffff,
                    (0.065 * highlight + 0.075 * edge) * edge + shine * (0.53 + 0.41 * highlight),
                );
                let pixel = &mut self.pixels[((y + j) * self.width + x + i) as usize];
                *pixel = blend(*pixel, color, d + 0.5);
            }
        }
    }

    pub fn scene(&mut self, [l, t, w, h]: Box4, r: i32, active: bool, groups: bool) {
        if l < 0 || t < 0 || l + w > self.width || t + h > self.height || w <= 0 || h <= 0 {
            return;
        }
        let step = 706. / w as f32;
        let height = h as f32 * step;
        // 远近山脊依次在湖畔落下，水面在右侧保留一条暖色反光。
        for i in 0..w {
            let x = (i as f32 + 0.5) * step;
            let far = ridge(
                x,
                &[
                    (0., 75.),
                    (60., 96.),
                    (123., 64.),
                    (218., 117.),
                    (298., 80.),
                    (404., 124.),
                    (493., 90.),
                    (544., 121.),
                    (616., 61.),
                    (642., 81.),
                    (706., 47.),
                ],
            );
            let middle = ridge(
                x,
                &[
                    (0., 62.),
                    (57., 86.),
                    (95., 82.),
                    (174., 116.),
                    (276., 129.),
                    (340., 117.),
                    (449., 132.),
                    (570., 103.),
                    (639., 85.),
                    (661., 88.),
                    (706., 69.),
                ],
            );
            let near = ridge(
                x,
                &[
                    (0., 88.),
                    (73., 106.),
                    (164., 123.),
                    (217., 146.),
                    (478., 146.),
                    (582., 117.),
                    (651., 106.),
                    (706., 80.),
                ],
            );
            let left = if x < 353. { x } else { 706. - x };
            let bank = if x < 353. {
                123. + 0.41 * x
            } else {
                141. + 0.33 * left
            };
            let pines = if left < 135. {
                let k = left / 15.;
                let top = (1. - (k.fract() - 0.5).abs() * 2.) * (1. - left / 135.);
                top * (31. + (k.floor() * 4.26).sin() * 9.)
            } else {
                0.
            };
            let glow = (x - 559.).powi(2);
            let corner = (r - i.min(w - 1 - i)) as f32 - 0.5;
            for j in 0..h {
                let y = (j as f32 + 0.5) * 233. / h as f32;
                let sun = glow + ((y - 79.) * height / 233.).powi(2);
                let mut color = blend(0xc6dbdf, 0xffefd8, y / 137.);
                color = blend(color, 0xffefba, (1. - sun / 26000.).max(0.) * 0.7);
                if sun < 620. {
                    color = blend(color, 0xfffbdc, (611. - sun) * 0.036);
                }
                if y > far {
                    color = 0xb1ced0;
                }
                if y > middle {
                    color = 0x8cbabb;
                }
                if y > near {
                    color = 0x5b8e97;
                }
                if y >= 144. {
                    color = blend(0xd5e2d7, 0x52989c, (y - 144.) / 86.);
                    if (y - 144.) % 5. < 1.2
                        && (x - 559. + (y * 1.6).floor().sin() * 15.).abs()
                            < 41. - (y - 144.) * 0.38
                    {
                        color = blend(color, 0xfff8d2, 0.88);
                    }
                }
                if y > bank - 18. - pines {
                    color = 0x356875;
                }
                if y > bank {
                    color = 0x103f50;
                }
                let dy = (r - j) as f32 - 0.5;
                let pixel = &mut self.pixels[((j + t) * self.width + l + i) as usize];
                *pixel = if dy > 0. && corner > 0. {
                    blend(
                        *pixel,
                        color,
                        r as f32 + 0.5 - (dy * dy + corner * corner).sqrt(),
                    )
                } else {
                    color
                };
            }
        }
        // 窄屏先压低山景，再等比缩小前景浮窗。
        let s = (h as f32 / 233.).min(w as f32 / 706.);
        let px = |v: i32| (s * v as f32).round() as i32;
        let rect = |x, y, a, b| [l + w / 2 + px(x), t + h / 2 + px(y), px(a), px(b)];
        self.glass(rect(-145, -79, 240, 136), px(14), 0xb7d5d8, 0.29);
        self.glass(rect(-100, -51, 242, 139), px(15), 0xf5ffff, 0.31);
        self.glass(rect(-98, -50, 238, 29), px(12), 0xffffff, 0.49);
        for i in 0..3 {
            self.solid(
                rect(-85 + i * 12, -38, 7, 6),
                px(2),
                [0x417881, 0x7eaeae, 0xdaaf77][i as usize],
            );
        }
        let ink = if groups {
            0x366b93
        } else if active {
            0x187a61
        } else {
            0x24545e
        };
        let tag = rect(-5, -4, 53, 48);
        self.glass(tag, px(12), ink, 0.96);
        self.mark(
            inset(tag, px(8)),
            if groups {
                Mark::Stack
            } else if active {
                Mark::Check
            } else {
                Mark::Window
            },
            0xffffff,
        );
    }
}

fn ridge(x: f32, points: &[(f32, f32)]) -> f32 {
    for pair in points.windows(2) {
        let [(a, b), (c, d)] = [pair[0], pair[1]];
        if x <= c {
            return b + (d - b) * (x - a) / (c - a);
        }
    }
    0.
}
