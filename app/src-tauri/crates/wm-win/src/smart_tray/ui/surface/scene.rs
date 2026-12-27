//! 解释开窗动作的示意图。图形仅由圆角窗、适窗标记和工具构成，与真实窗口无关。
use super::*;

struct Illustration<'a> {
    sheet: &'a mut Surface,
    palette: Palette,
    left: i32,
    top: i32,
    scale: f32,
}

impl Surface {
    pub fn scene(&mut self, [x, y, w, h]: Box4, active: bool, groups: bool, palette: Palette) {
        let scale = (w as f32 / 336.).min(h as f32 / 250.);
        let mut illustration = Illustration {
            sheet: self,
            palette,
            scale,
            left: x + (w - (336. * scale).round() as i32) / 2,
            top: y + (h - (250. * scale).round() as i32) / 2,
        };
        if groups {
            illustration.group()
        } else {
            illustration.fit(active)
        }
    }
}

impl Illustration<'_> {
    fn px(&self, dip: i32) -> i32 {
        (dip as f32 * self.scale).round() as i32
    }

    fn rect(&self, [x, y, w, h]: Box4) -> Box4 {
        [
            self.left + self.px(x),
            self.top + self.px(y),
            self.px(x + w) - self.px(x),
            self.px(y + h) - self.px(y),
        ]
    }

    fn fill(&mut self, rect: Box4, r: i32, ink: Color) {
        self.sheet.solid(self.rect(rect), self.px(r), ink);
    }

    // 用轮廓和标题栏区分重叠窗口，不叠阴影或折射层。
    fn window(&mut self, rect: Box4, fill: Color, accent: Color) {
        let p = self.palette;
        let [x, y, w, _] = rect;
        let stroke = self.px(1).max(1);
        self.sheet.frame(
            self.rect(rect),
            self.px(10),
            p.tone(0xc4cdce, 0x627073),
            stroke,
            fill,
        );
        self.fill([x + 11, y + 9, 8, 8], 2, accent);
        self.fill(
            [x + 24, y + 11, 38, 4],
            2,
            blend(fill, p.tone(0x415258, 0xd7e7ea), 0.28),
        );
        let right = x + w;
        self.fill([right - 42, y + 13, 7, 1], 0, p.tone(0x829295, 0xa2adaf));
        self.sheet.outline(
            self.rect([right - 28, y + 10, 7, 7]),
            self.px(1),
            stroke as f32,
            p.tone(0x829295, 0xa2adaf),
        );
        self.sheet.mark(
            self.rect([right - 17, y + 8, 11, 11]),
            Mark::Close,
            p.tone(0x738386, 0xaab6ba),
        );
    }

    fn fit(&mut self, active: bool) {
        let p = self.palette;
        self.window(
            [33, 32, 190, 124],
            p.tone(0xe6eeef, 0x3b494e),
            p.tone(0x5a829e, 0x8db6d5),
        );
        self.fill([43, 60, 170, 86], 5, p.tone(0xd4e2e6, 0x303d41));
        self.window(
            [81, 66, 217, 142],
            p.tone(0xf5f7f8, 0x393d40),
            p.tone(0x177467, 0x2a9485),
        );
        self.fill([90, 92, 199, 107], 5, p.tone(0xffffff, 0x242829));
        self.fill([99, 101, 63, 89], 4, p.tone(0x3d8b82, 0x5bb7ab));
        self.fill([168, 101, 112, 47], 4, p.tone(0x99c8c2, 0x467f78));
        self.fill([168, 154, 112, 36], 4, p.tone(0xcde5df, 0x375953));
        if active {
            self.fill([168, 48, 44, 33], 6, p.tone(0x106c62, 0x167767));
            self.sheet
                .mark(self.rect([178, 52, 24, 24]), Mark::Check, 0xffffff);
        } else {
            self.sheet.frame(
                self.rect([251, 167, 54, 47]),
                self.px(7),
                p.tone(0xa4c3bd, 0x4b736c),
                self.px(1).max(1),
                p.tone(0xe8f4f1, 0x243e3b),
            );
            self.sheet.mark(
                self.rect([264, 177, 27, 27]),
                Mark::Expand,
                p.tone(0x105b57, 0x83dacc),
            );
        }
    }

    fn group(&mut self) {
        let p = self.palette;
        // 用与组签一致的成员色区分层次，示意图不表示真实应用。
        self.window(
            [91, 28, 211, 126],
            p.tone(0xf4ede0, 0x514536),
            p.tone(0x96621f, 0xe3b06d),
        );
        self.window(
            [34, 54, 211, 126],
            p.tone(0xe1eaf3, 0x3a4b5d),
            p.tone(0x436ea0, 0x89b8eb),
        );
        self.window(
            [69, 87, 211, 126],
            p.tone(0xf5f7f8, 0x393d40),
            p.tone(0x177467, 0x2a9485),
        );
        self.fill([78, 113, 193, 91], 5, p.tone(0xffffff, 0x242829));
        self.fill([87, 122, 46, 73], 4, p.tone(0xdcebe8, 0x355651));
        self.fill([142, 122, 120, 40], 4, p.tone(0x8dbeb6, 0x59a297));
        self.fill([142, 170, 56, 25], 4, p.tone(0xd2e8e4, 0x446d68));
        self.fill([206, 170, 56, 25], 4, p.tone(0xd2e8e4, 0x446d68));
        self.sheet.frame(
            self.rect([117, 53, 133, 34]),
            self.px(7),
            p.tone(0xc4cdce, 0x627073),
            self.px(1).max(1),
            p.tone(0xfafafa, 0x242829),
        );
        self.fill([122, 58, 26, 24], 4, p.tone(0x7092b9, 0x84aed7));
        self.fill([152, 58, 47, 24], 4, p.tone(0x177467, 0x2a9485));
        self.sheet
            .mark(self.rect([166, 60, 19, 19]), Mark::Check, 0xffffff);
        self.fill([203, 58, 26, 24], 4, p.tone(0xb4874f, 0xd0a365));
        for i in 0..3 {
            self.fill([233 + i * 5, 68, 3, 3], 1, p.tone(0x555a5c, 0xcbd4d5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn illustrations_fit_short_and_fractional_work_areas() {
        for (w, h) in [(174, 104), (348, 288), (435, 260), (609, 504)] {
            for groups in [false, true] {
                for p in [LIGHT, Palette::application(Some(0))] {
                    let mut s = Surface::new(w + 4, h + 4, p.paper);
                    s.scene([2, 2, w, h], false, groups, p);
                    for i in 0..s.height {
                        for j in 0..s.width {
                            if !(2..h + 2).contains(&i) || !(2..w + 2).contains(&j) {
                                assert_eq!(s.pixels[(i * s.width + j) as usize], p.paper);
                            }
                        }
                    }
                }
            }
        }
    }
}
