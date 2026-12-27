//! 只在导航和示意图里的浮动工具表现玻璃。正文各页使用同一白底与分隔线。
use super::*;

fn px(n: i32) -> i32 {
    view().px(n)
}

impl Page {
    pub(super) unsafe fn shell(&mut self, hwnd: HWND) {
        let v = view();
        let p = self.palette;
        let s = &mut self.sheet;
        let d = v.cut;
        s.solid(
            v.bounds([32, 31, 8, 18]),
            px(2),
            if p.high { p.ink } else { 0x286d6b },
        );
        s.solid(v.bounds([42, 31, 10, 9]), px(2), p.ink);
        s.solid(
            v.bounds([42, 42, 10, 7]),
            px(2),
            if p.high { p.focus } else { 0x6aaca6 },
        );
        let edge = if p.high { p.edge } else { 0xcddedc };
        let line = px(1).max(1);
        let [sx, sy, sw, _] = v.bounds([32, 505 - d, 108, 1]);
        s.solid([sx, sy, sw, line], 0, edge);
        s.frame(
            v.content([0, 8, 740, 608 - d]),
            px(14),
            if p.high { p.edge } else { 0xe1e9e7 },
            line,
            p.paper,
        );
        for y in v.dividers().into_iter().flatten() {
            let [x, y, w, _] = v.content([32, y, 684, 1]);
            s.solid([x, y, w, line], 0, if p.high { p.edge } else { 0xe3eaea });
        }
        if v.editing {
            for (i, id) in key_page::FIELDS.into_iter().enumerate() {
                let field = v.content(v.field(i as i32));
                let active = GetDlgItem(hwnd, id).is_ok_and(|edit| GetFocus() == edit);
                let ink = if active || HOT.get().0 == id {
                    p.focus
                } else if p.high {
                    p.edge
                } else {
                    0xb7c7c8
                };
                s.frame(
                    field,
                    px(7),
                    ink,
                    if p.high && active { px(2) } else { line },
                    p.paper,
                );
                if active && !p.high {
                    let [x, y, w, h] = field;
                    s.solid(
                        [x + px(5), y + h - px(2), w - px(10), px(2)],
                        px(1),
                        p.focus,
                    );
                }
            }
            return;
        }
        let group = v.section == groups::PAGE;
        let icon = v.content([32, 437 - d, 20, 20]);
        if group {
            s.mark(icon, Mark::Stack, p.link);
        } else {
            s.outline(inset(icon, px(2)), px(8), 1.5 * v.scale as f32, p.link);
            s.mark(inset(icon, px(2)), Mark::Clock, p.link);
        }
        if v.section == APPS {
            if ROWS.with_borrow(Vec::is_empty) {
                let y = v.empty_center();
                let shadow = if p.high { p.edge } else { 0xabcac7 };
                let fill = if p.high { p.paper } else { 0xe3f1ee };
                s.frame(v.content([340, y - 32, 56, 38]), px(8), shadow, line, fill);
                s.frame(
                    v.content([353, y - 42, 56, 38]),
                    px(8),
                    p.link,
                    line,
                    p.paper,
                );
                s.solid(v.content([358, y - 37, 46, 6]), px(3), fill);
                self.tag(v.content([390, y - 17, 24, 24]), p.link, Mark::Add);
            }
            return;
        }
        let rect = v.illustration();
        if p.high {
            let [x, y, w, h] = rect;
            let panel = [x + w / 2 - px(90), y + h / 2 - px(55), px(180), px(110)];
            s.frame(panel, px(10), p.edge, px(2), p.paper);
            s.mark(
                [x + w / 2 - px(20), y + h / 2 - px(20), px(40), px(40)],
                if group { Mark::Stack } else { Mark::Fit },
                p.ink,
            );
        } else {
            let live = if group {
                groups::active()
            } else {
                BROAD.get() && ACTIVE.get()
            };
            s.scene(rect, live, group);
        }
    }

    pub(super) fn navigation(
        &mut self,
        id: i32,
        title: &str,
        pressed: bool,
        hover: bool,
        focused: bool,
    ) {
        let p = self.palette;
        let selected = view().page() == id;
        let light = motion::frame(id).filter(|_| !p.high);
        let mut ink = if selected {
            p.link
        } else if p.high {
            p.ink
        } else {
            0x36494b
        };
        let s = &mut self.sheet;
        let rect = [0, 0, s.width, s.height];
        let plain = inset(rect, px(3));
        let inner = light.map_or(plain, |l| l.compressed(plain, px(1)));
        let r = px(9);
        if selected || pressed || hover || light.is_some() {
            if p.high {
                s.solid(inner, r, p.focus);
                ink = p.on;
            } else if selected {
                let [x, y, w, h] = inner;
                let lift = light.map_or(if pressed { 0.55 } else { 1. }, |l| {
                    1. - l.pressure.clamp(0., 1.) * 0.45
                });
                s.shade([x, y + px(1), w, h], r, px(3), 0.12 * lift);
                let tint = if pressed && light.is_none() {
                    0xc5e7e1
                } else {
                    0xffffff
                };
                s.glass(
                    inner,
                    r,
                    tint,
                    if hover && light.is_none() { 0.82 } else { 0.62 },
                );
            } else if let Some(l) = light {
                s.glass_fade(inner, r, p.paper, 0.68, l.hover.max(l.pressure));
                ink = blend(ink, p.link, l.hover);
            } else {
                s.solid(inner, r, if pressed { 0xd1e6e3 } else { 0xf6faf9 });
            }
        }
        if let Some(l) = light {
            s.sheen(inner, r, l, Tone::Light);
        }
        // 焦点与当前页是两个独立状态。与其余按钮保持同一外框间距与线宽，高对比下不紧贴内块。
        if focused {
            let mark = if p.high { p.ink } else { p.focus };
            s.outline(rect, r + px(3), px(2) as f32, mark);
        }
        let h = s.height;
        let offset = light.map_or(if pressed { px(1) } else { 0 }, |l| l.offset(px(1)));
        if selected {
            s.solid([px(10), h / 2 - px(8) + offset, px(3), px(16)], px(2), ink);
        }
        let y = (h - px(20)) / 2 + offset;
        let icon = [px(23), y, px(20), px(20)];
        match id {
            groups::PAGE => s.mark(icon, Mark::Stack, ink),
            HOME => s.mark(icon, Mark::Window, ink),
            APPS => {
                // 统一格距，避免 125% 等非整数缩放下横纵间隙出现 1 像素偏差。
                let (ox, oy, step, cell) = (px(25), y + px(2), px(9), px(7));
                for i in 0..4 {
                    let rect = [ox + (i % 2) * step, oy + (i / 2) * step, cell, cell];
                    s.outline(rect, px(2), 1.35 * view().scale as f32, ink);
                }
            }
            _ => s.mark(icon, Mark::Keys, ink),
        }
        self.label(
            title,
            fonts()[if selected { 2 } else { 0 }],
            [px(54), offset, px(94), h],
            ink,
            DT_LEFT,
        );
    }

    pub(super) fn badge(&mut self, title: &str) {
        let p = self.palette;
        let (color, mark) = if !key_page::available() {
            (p.quiet, Mark::Minus)
        } else if !ACTIVE.get() && can_pause() {
            (if p.high { p.quiet } else { PAUSED }, Mark::Pause)
        } else if BROAD.get() || ROWS.with_borrow(|rows| rows.iter().any(|r| r.enabled)) {
            (p.link, Mark::Check)
        } else {
            (p.quiet, Mark::Fit)
        };
        let h = self.sheet.height;
        self.tag([px(24), (h - px(18)) / 2, px(18), px(18)], color, mark);
        self.label(
            title,
            fonts()[0],
            [px(54), 0, self.sheet.width - px(58), h],
            p.ink,
            DT_LEFT,
        );
    }

    pub(super) unsafe fn shortcuts(&mut self, dc: HDC) -> bool {
        let Some(names) = key_page::names() else {
            return false;
        };
        let p = self.palette;
        let small = fonts()[3];
        let old = SelectObject(dc, small);
        let widths = names.each_ref().map(|name| {
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &name.encode_utf16().collect::<Vec<_>>(), &mut size);
            size.cx + px(24)
        });
        SelectObject(dc, old);
        let w = self.sheet.width;
        let h = self.sheet.height;
        let left = px(44);
        let widest = *widths.iter().max().unwrap_or(&0);
        if widest + left > w / 3 - px(8) {
            return false;
        }
        let line = px(1).max(1);
        for (i, (action, keys)) in ["试调", "添加", "撤销"].into_iter().zip(names).enumerate()
        {
            // 对齐首尾，中间一组居中。快捷键长度变化时保持三个键帽同宽。
            let x = (w - widest - left) * i as i32 / 2;
            let rect = [x + left, (h - px(28)) / 2, widest, px(28)];
            self.label(action, fonts()[0], [x, 0, left, h], p.quiet, DT_LEFT);
            if p.high {
                self.sheet.frame(rect, px(6), p.edge, line, p.paper);
            } else {
                let [rx, ry, rw, rh] = rect;
                self.sheet.solid([rx, ry + line, rw, rh], px(6), 0xd8e2e1);
                self.sheet.solid(rect, px(6), p.edge);
                self.sheet
                    .plate(inset(rect, line), px(6) - line, 0xfbfdfd, 0xf2f6f5);
            }
            self.label(&keys, small, rect, p.ink, DT_CENTER);
        }
        true
    }
}
