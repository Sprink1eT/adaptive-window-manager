//! 解释开窗动作的示意图。图形仅由圆角窗、适窗标记和工具构成，与真实窗口无关。
use super::*;

struct Illustration<'a> {
    sheet: &'a mut Surface,
    left: i32,
    top: i32,
    scale: f32,
}

impl Surface {
    pub fn scene(&mut self, [x, y, w, h]: Box4, active: bool, groups: bool) {
        let scale = (w as f32 / 336.).min(h as f32 / 250.);
        let mut illustration = Illustration {
            sheet: self,
            scale,
            left: x + (w - (336. * scale).round() as i32) / 2,
            top: y + (h - (250. * scale).round() as i32) / 2,
        };
        if groups {
            illustration.group(active)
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

    // 下方柔影承托不透明纸面，轮廓和窗口内部之间的半径差恰好等于内距。
    fn window(&mut self, rect: Box4, top: Color, bottom: Color) {
        let [x, y, w, h] = rect;
        let panel = self.rect(rect);
        let radius = self.px(15);
        self.sheet
            .shade(self.rect([x, y + 5, w, h]), radius, self.px(17), 0.09);
        self.sheet
            .shade(self.rect([x, y + 2, w, h]), radius, self.px(6), 0.06);
        self.sheet.solid(panel, radius, 0xffffff);
        let line = self.px(1).max(1);
        self.sheet
            .plate(inset(panel, line), radius - line, top, bottom);
        for i in 0..3 {
            self.fill(
                [x + 13 + 9 * i, y + 11, 5, 5],
                2,
                blend(top, 0x365e62, 0.31),
            );
        }
    }

    fn fit(&mut self, active: bool) {
        self.window([33, 32, 190, 124], 0xd5ece9, 0x9bcac8);
        self.fill([43, 60, 170, 86], 6, 0x93c3c4);
        self.window([81, 66, 217, 142], 0xffffff, 0xedf3f3);
        self.fill([90, 92, 199, 107], 6, 0xfdfefe);
        // 以留白和三块同系色表达可用空间，暗部只落在图示内部。
        let tile = self.rect([99, 101, 63, 89]);
        self.sheet.plate(tile, self.px(5), 0x64bab0, 0x247d7a);
        let tile = self.rect([168, 101, 112, 47]);
        self.sheet.plate(tile, self.px(5), 0x8bc7c6, 0x6eb6b1);
        self.fill([168, 154, 112, 36], 5, 0xc2e5dd);
        let tool = if active {
            [168, 48, 44, 33]
        } else {
            [251, 167, 54, 47]
        };
        let [x, y, w, h] = tool;
        let r = self.px(11);
        let panel = self.rect(tool);
        self.sheet
            .shade(self.rect([x, y + 4, w, h]), r, self.px(8), 0.07);
        if active {
            self.sheet.glass(panel, r, 0x097264, 0.97);
            self.sheet
                .mark(self.rect([178, 52, 24, 24]), Mark::Check, 0xffffff);
        } else {
            self.sheet.glass(panel, r, 0xf6fffd, 0.63);
            self.sheet
                .mark(self.rect([264, 177, 27, 27]), Mark::Expand, 0x105b57);
        }
    }

    fn group(&mut self, active: bool) {
        // 三个矩形与上沿的三个便签逐一对应。未开启时收淡当前便签，与首页双态保持一致。
        self.window([91, 28, 211, 126], 0xf7ead0, 0xe2c082);
        self.window([34, 54, 211, 126], 0xd9e9fa, 0x9dbedb);
        self.window([69, 87, 211, 126], 0xffffff, 0xebf3f1);
        self.fill([78, 113, 193, 91], 6, 0xfafcfc);
        self.fill([87, 122, 46, 73], 4, 0xe0edea);
        self.fill([142, 122, 120, 40], 4, 0x8dcac1);
        self.fill([142, 170, 56, 25], 4, 0xd7ebe5);
        self.fill([206, 170, 56, 25], 4, 0xd7ebe5);
        let r = self.px(10);
        self.sheet
            .shade(self.rect([125, 70, 133, 34]), r, self.px(8), 0.08);
        self.sheet
            .glass(self.rect([125, 67, 133, 34]), r, 0xffffff, 0.73);
        self.fill(
            [130, 72, 26, 24],
            5,
            if active { 0x608ec1 } else { 0x8eb1d4 },
        );
        self.fill(
            [160, 72, 47, 24],
            5,
            if active { 0x167b73 } else { 0x698f8d },
        );
        self.sheet.mark(
            self.rect([174, 74, 19, 19]),
            if active { Mark::Check } else { Mark::Stack },
            0xffffff,
        );
        self.fill(
            [211, 72, 26, 24],
            5,
            if active { 0xc48d3a } else { 0xd4ae73 },
        );
        for i in 0..3 {
            self.fill([241 + i * 5, 82, 3, 3], 1, 0x496462);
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
                for active in [false, true] {
                    let mut s = Surface::new(w + 4, h + 4, 0xffffff);
                    s.scene([2, 2, w, h], active, groups);
                    for i in 0..s.height {
                        for j in 0..s.width {
                            if !(2..h + 2).contains(&i) || !(2..w + 2).contains(&j) {
                                assert_eq!(s.pixels[(i * s.width + j) as usize], 0xffffff);
                            }
                        }
                    }
                }
            }
        }
        let mut off = Surface::new(348, 288, 0xffffff);
        let mut on = Surface::new(348, 288, 0xffffff);
        off.scene([0, 0, 348, 288], false, true);
        on.scene([0, 0, 348, 288], true, true);
        assert_ne!(off.pixels, on.pixels);
    }
}
