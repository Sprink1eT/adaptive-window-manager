//! 中性导航与内容分层。只在选中的导航项叠一层轻透的强调色。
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
            if p.high {
                p.ink
            } else {
                p.tone(0x286d6b, 0x83dacc)
            },
        );
        s.solid(v.bounds([42, 31, 10, 9]), px(2), p.ink);
        s.solid(
            v.bounds([42, 42, 10, 7]),
            px(2),
            if p.high {
                p.focus
            } else {
                p.tone(0x6aaca6, 0x519f96)
            },
        );
        let edge = if p.high {
            p.edge
        } else {
            p.tone(0xdadadd, 0x414245)
        };
        s.solid(v.bounds([32, 505 - d, 108, 1]), 0, edge);
        s.frame(
            v.content([0, 8, 740, 608 - d]),
            px(10),
            if p.high {
                p.edge
            } else {
                p.tone(0xe1e1e3, 0x404142)
            },
            1,
            p.paper,
        );
        for y in v.dividers().into_iter().flatten() {
            let [x, y, w, _] = v.content([32, y, 684, 1]);
            s.solid(
                [x, y, w, px(1)],
                0,
                if p.high {
                    p.edge
                } else {
                    p.tone(0xe7e7e8, 0x424345)
                },
            );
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
                    p.tone(0xbcbec1, 0x717579)
                };
                s.frame(
                    field,
                    px(7),
                    ink,
                    if p.high && active { px(2) } else { px(1) },
                    p.paper,
                );
                if active {
                    let [x, y, w, h] = field;
                    s.solid([x + px(4), y + h - px(2), w - px(8), px(2)], px(1), p.focus);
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
                let stroke = if p.high {
                    p.edge
                } else {
                    p.tone(0xabcac7, 0x50807b)
                };
                let fill = if p.high {
                    p.paper
                } else {
                    p.tone(0xe3f1ee, 0x263f3d)
                };
                s.frame(v.content([340, y - 32, 56, 38]), px(8), stroke, px(1), fill);
                s.frame(
                    v.content([353, y - 42, 56, 38]),
                    px(8),
                    p.link,
                    px(1),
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
            s.scene(rect, BROAD.get() && ACTIVE.get(), group, p);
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
        let motion = motion::frame(id).filter(|_| !p.high);
        let mut ink = if selected {
            p.link
        } else if p.high {
            p.ink
        } else {
            p.tone(0x353638, 0xe6e7e9)
        };
        let s = &mut self.sheet;
        let rect = [0, 0, s.width, s.height];
        let plain = inset(rect, px(3));
        let inner = motion.map_or(plain, |l| l.compressed(plain, px(1)));
        let r = px(6);
        if selected || pressed || hover || motion.is_some() {
            if p.high {
                s.solid(inner, r, p.focus);
                ink = p.on;
            } else {
                // 在均匀底色上预混即可，指针在同一个控件内滑动时不采样、不重画。
                let feedback = motion.unwrap_or(surface::Feedback {
                    hover: if hover { 1. } else { 0. },
                    pressure: if pressed { 1. } else { 0. },
                });
                let fill = if selected { p.navigation() } else { p.base };
                s.solid(inner, r, feedback.fill(fill, false, p.dark));
            }
        }
        // 焦点与当前页是两个独立状态。焦点环只描边，不覆盖下层的选中材质。
        if focused {
            let mark = if p.high { p.ink } else { p.focus };
            s.outline(
                inset(rect, px(1)),
                r + px(2),
                if p.high {
                    px(2) as f32
                } else {
                    1.2 * view().scale as f32
                },
                mark,
            );
        }
        let h = s.height;
        if selected {
            s.solid([px(10), h / 2 - px(8), px(3), px(16)], px(1), ink);
        }
        let offset = motion.map_or(if pressed { px(1) } else { 0 }, |l| l.offset(px(1)));
        let y = (h - px(20)) / 2 + offset;
        let icon = [px(23), y, px(20), px(20)];
        match id {
            groups::PAGE => s.mark(icon, Mark::Stack, ink),
            HOME => s.mark(icon, Mark::Window, ink),
            APPS => {
                for i in 0..4 {
                    let rect = [px(25 + i % 2 * 9), y + px(2 + i / 2 * 9), px(7), px(7)];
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
            (p.quiet, Mark::Pause)
        } else if BROAD.get() || ROWS.with_borrow(|rows| rows.iter().any(|r| r.enabled)) {
            (p.link, Mark::Check)
        } else {
            (p.quiet, Mark::Fit)
        };
        let h = self.sheet.height;
        self.tag([px(24), (h - px(18)) / 2, px(18), px(18)], color, mark);
        self.label(title, fonts()[0], [px(54), 0, px(98), h], p.ink, DT_LEFT);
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
        for (i, (action, keys)) in ["试调", "添加", "撤销"].into_iter().zip(names).enumerate()
        {
            // 对齐首尾，中间一组居中。快捷键长度变化时保持三个键帽同宽。
            let x = (w - widest - left) * i as i32 / 2;
            let rect = [x + left, (h - px(28)) / 2, widest, px(28)];
            self.label(action, fonts()[0], [x, 0, left, h], p.quiet, DT_LEFT);
            self.sheet.frame(
                rect,
                px(6),
                p.edge,
                px(1),
                if p.high {
                    p.paper
                } else {
                    p.tone(0xf6f6f7, 0x393a3b)
                },
            );
            self.label(&keys, small, rect, p.ink, DT_CENTER);
        }
        true
    }
}
