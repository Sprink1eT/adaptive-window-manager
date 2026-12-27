//! 每个可操作区域与原有 HWND 一致。行内文字分别裁切，程序名不能挤走状态或已认可的尺寸。
use super::*;

const GOOD: Color = 0x19805f;
const BLUE: Color = 0x3973aa;
const PAUSED: Color = 0x996020;

fn px(n: i32) -> i32 {
    view().px(n)
}

fn focus(hwnd: HWND) -> bool {
    unsafe { GetFocus() == hwnd }
}

impl Page {
    pub(super) unsafe fn shell(&mut self, hwnd: HWND) {
        let v = view();
        let p = self.palette;
        let s = &mut self.sheet;
        // 预览外壳的适窗标志：左 8 × 18，右侧 10 × 9 和 10 × 7，相邻边距 2。
        s.solid(
            v.bounds([25, 25, 8, 18]),
            px(2),
            if p.high { p.ink } else { 0x356975 },
        );
        s.solid(v.bounds([35, 25, 10, 9]), px(2), p.ink);
        s.solid(
            v.bounds([35, 36, 10, 7]),
            px(2),
            if p.high { p.focus } else { 0x6aa8a8 },
        );
        for card in v.cards() {
            if card[2] == 0 {
                continue;
            }
            let [x, y, w, h] = v.content(card);
            if !p.high {
                s.solid([x, y + px(3), w, h], px(15), 0xdfe4de);
            }
            s.frame(
                [x, y, w, h],
                px(15),
                if p.high { p.edge } else { 0xd3dcd8 },
                1,
                p.paper,
            );
        }
        if v.editing {
            for (i, id) in key_page::FIELDS.into_iter().enumerate() {
                let field = v.content(v.field(i as i32));
                let active = GetDlgItem(hwnd, id).is_ok_and(focus);
                let color = if active || HOT.get().0 == id {
                    p.focus
                } else if p.high {
                    p.edge
                } else {
                    0xc1c5c7
                };
                s.frame(field, px(9), color, if active { px(2) } else { 1 }, p.paper);
            }
        } else {
            let icon = v.content([40, 459 - v.cut, 20, 20]);
            s.plate(
                icon,
                px(6),
                if p.high { p.focus } else { 0x568dbe },
                p.focus,
            );
            s.mark(inset(icon, px(1)), Mark::Clock, p.on);
            if v.section != APPS {
                let rect = v.content([21, 95, 706, 233 - v.cut]);
                if p.high {
                    let [x, y, w, h] = rect;
                    s.frame(
                        [x + w / 2 - px(90), y + h / 2 - px(55), px(180), px(110)],
                        px(10),
                        p.edge,
                        px(2),
                        p.paper,
                    );
                    s.mark(
                        [x + w / 2 - px(20), y + h / 2 - px(20), px(40), px(40)],
                        Mark::Window,
                        p.ink,
                    );
                } else {
                    s.scene(
                        rect,
                        px(14),
                        BROAD.get() && ACTIVE.get(),
                        v.section == groups::PAGE,
                    );
                }
            } else if ROWS.with_borrow(Vec::is_empty) {
                let y = v.empty_center();
                let fill = if p.high { p.paper } else { 0xeff6fb };
                let shadow = if p.high { p.edge } else { 0xbed4e7 };
                s.frame(
                    v.content([331, y - 31, 64, 44]),
                    px(10),
                    shadow,
                    px(2),
                    fill,
                );
                s.frame(
                    v.content([349, y - 39, 64, 44]),
                    px(10),
                    p.focus,
                    px(2),
                    p.paper,
                );
                s.solid(v.content([356, y - 32, 50, 6]), px(2), shadow);
                self.tag(v.content([394, y - 14, 24, 24]), GOOD, Mark::Check);
            }
        }
    }

    fn tag(&mut self, rect: Box4, color: Color, glyph: Mark) {
        let p = self.palette;
        let (start, end) = if p.high {
            (p.focus, p.focus)
        } else {
            (blend(color, p.paper, 0.12), color)
        };
        self.sheet.plate(rect, px(6), start, end);
        self.sheet.mark(inset(rect, px(1)), glyph, p.on);
    }

    fn badge(&mut self, title: &str) {
        let p = self.palette;
        let (color, mark) = if !key_page::available() {
            (PAUSED, Mark::Minus)
        } else if !ACTIVE.get() && can_pause() {
            (PAUSED, Mark::Pause)
        } else if BROAD.get() {
            (GOOD, Mark::Check)
        } else if ROWS.with_borrow(Vec::is_empty) {
            (BLUE, Mark::Add)
        } else if ROWS.with_borrow(|r| r.iter().all(|row| !row.enabled)) {
            (p.quiet, Mark::Minus)
        } else {
            (GOOD, Mark::Check)
        };
        let (w, h) = (self.sheet.width, self.sheet.height);
        let edge = if p.high {
            p.edge
        } else {
            blend(p.paper, color, 0.23)
        };
        self.sheet.frame([0, 0, w, h], px(10), edge, 1, p.paper);
        self.tag([px(5), (h - px(22)) / 2, px(22), px(22)], color, mark);
        self.label(
            title,
            fonts()[3],
            [px(29), 0, w - px(33), h],
            p.ink,
            DT_CENTER,
        );
    }

    pub(super) unsafe fn rows(&mut self, hwnd: HWND) {
        let [body, _, _, small] = fonts();
        let p = self.palette;
        let first = SendMessageW(hwnd, LB_GETTOPINDEX, WPARAM(0), LPARAM(0)).0 as usize;
        let selection = SendMessageW(hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        let active = ACTIVE.get();
        let focused = focus(hwnd);
        let w = self.sheet.width;
        let h = SendMessageW(hwnd, LB_GETITEMHEIGHT, WPARAM(0), LPARAM(0)).0 as i32;
        if h <= 0 {
            return;
        }
        ROWS.with_borrow(|rows| {
            for (i, row) in rows.iter().enumerate().skip(first) {
                let y = (i - first) as i32 * h;
                if y >= self.sheet.height {
                    break;
                }
                let selected = i == selection;
                let hover = HOT.get() == (LIST, i as isize);
                let bounds = [0, y + px(1), w, h - px(2)];
                let (mut ink, mut quiet) = (p.ink, p.quiet);
                if selected || hover {
                    let fill = if p.high {
                        if selected {
                            ink = p.on;
                            quiet = p.on;
                            p.focus
                        } else {
                            p.paper
                        }
                    } else if selected && hover {
                        0xddebf9
                    } else if selected {
                        0xe7f1fb
                    } else {
                        0xf2f5f7
                    };
                    let edge = if selected && focused {
                        if p.high {
                            p.on
                        } else {
                            p.focus
                        }
                    } else if p.high {
                        p.edge
                    } else if selected {
                        0xc0d7ef
                    } else {
                        fill
                    };
                    self.sheet.frame(
                        bounds,
                        px(9),
                        edge,
                        if selected && focused { px(2) } else { 1 },
                        fill,
                    );
                }
                let (state, color, glyph) = if !row.enabled {
                    ("已停用", p.quiet, Mark::Minus)
                } else if !active {
                    ("待恢复", PAUSED, Mark::Pause)
                } else if row.button.choice == Choice::Revert {
                    ("本次试调", BLUE, Mark::Check)
                } else {
                    ("智能适配", GOOD, Mark::Check)
                };
                let tint = if p.high {
                    ink
                } else {
                    blend(color, p.ink, 0.18)
                };
                let center = y + h / 2;
                let glyph_box = [px(13), center - px(10), px(20), px(20)];
                self.tag(glyph_box, color, glyph);
                self.label(state, small, [px(41), y, px(78), h], tint, DT_LEFT);
                self.label(&row.name, body, [px(115), y, w - px(324), h], ink, DT_LEFT);
                let [width, height] = row.approved_size;
                self.label("已认可", small, [w - px(183), y, px(50), h], quiet, DT_LEFT);
                self.label(
                    &format!("{width} × {height}"),
                    body,
                    [w - px(133), y, px(117), h],
                    ink,
                    DT_RIGHT,
                );
            }
        });
    }

    unsafe fn shortcuts(&mut self, dc: HDC) -> bool {
        let Some(names) = key_page::names() else {
            return false;
        };
        let p = self.palette;
        let small = fonts()[3];
        let old = SelectObject(dc, small);
        let widths = names.each_ref().map(|name| {
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &name.encode_utf16().collect::<Vec<_>>(), &mut size);
            size.cx + px(16)
        });
        SelectObject(dc, old);
        let room = self.sheet.width - widths.iter().sum::<i32>() - 3 * px(33);
        if room < px(12) {
            return false;
        }
        let gap = (room / 2).min(px(18));
        let mut x = 0;
        for ((action, keys), w) in ["试调", "添加", "撤销"].into_iter().zip(names).zip(widths)
        {
            let rect = [x + px(33), px(7), w, px(26)];
            self.label(
                action,
                small,
                [x, 0, px(32), self.sheet.height],
                p.quiet,
                DT_LEFT,
            );
            self.sheet.frame(
                rect,
                px(6),
                if p.high { p.edge } else { 0xc8d5d4 },
                1,
                p.paper,
            );
            if !p.high {
                self.sheet.plate(inset(rect, 1), px(5), p.paper, 0xf4f8f7);
            }
            self.label(&keys, small, rect, p.ink, DT_CENTER);
            x += px(33) + w + gap;
        }
        true
    }

    fn navigation(&mut self, id: i32, title: &str, pressed: bool, hover: bool, focus: bool) {
        let p = self.palette;
        let selected = view().page() == id;
        let mut ink = if selected || p.high { p.ink } else { 0x354544 };
        let s = &mut self.sheet;
        let rect = [0, 0, s.width, s.height];
        let inner = inset(rect, px(3));
        if focus {
            s.frame(rect, px(11), p.focus, px(2), p.base);
        }
        if selected || pressed || hover {
            if p.high {
                s.solid(inner, px(8), p.focus);
                ink = p.on;
            } else {
                let (color, t) = if pressed {
                    (0x83aca6, 0.42)
                } else if selected {
                    (0xffffff, if hover { 0.81 } else { 0.57 })
                } else {
                    (0xffffff, 0.31)
                };
                s.glass(inner, px(8), color, t);
            }
        }
        let h = s.height;
        if selected {
            s.solid([px(3), h / 2 - px(9), px(3), px(18)], px(1), ink);
        }
        let y = (h - px(20)) / 2 + if pressed { px(1) } else { 0 };
        let icon = [px(17), y, px(20), px(20)];
        match id {
            groups::PAGE => s.mark(icon, Mark::Stack, ink),
            HOME => s.mark(icon, Mark::Window, ink),
            APPS => {
                for i in 0..4 {
                    let rect = [px(19 + i % 2 * 9), y + px(2 + i / 2 * 9), px(7), px(7)];
                    let fill = s.pixels
                        [((rect[1] + rect[3] / 2) * s.width + rect[0] + rect[2] / 2) as usize];
                    s.frame(rect, px(1), ink, px(1), fill);
                }
            }
            _ => s.mark(icon, Mark::Keys, ink),
        }
        self.label(
            title,
            fonts()[if selected { 2 } else { 0 }],
            [px(49), 0, px(96), h],
            ink,
            DT_LEFT,
        );
    }

    pub(super) unsafe fn control(&mut self, hwnd: HWND, id: i32, dc: HDC) {
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        if id == BADGE {
            self.badge(&title);
            return;
        }
        let [body, _, lead, _] = fonts();
        let p = self.palette;
        let bounds = [0, 0, self.sheet.width, self.sheet.height];
        match id {
            BRAND => return self.label(&title, lead, bounds, p.ink, DT_LEFT),
            1 | 300 => return self.label(&title, fonts()[1], bounds, p.ink, DT_LEFT),
            301 => return self.label(&title, body, bounds, p.quiet, DT_LEFT),
            key_page::SUMMARY if self.shortcuts(dc) => return,
            key_page::SUMMARY => {
                return self.label(&title, fonts()[3], bounds, p.ink, DT_WORDBREAK)
            }
            17 | STATUS | key_page::STATUS => {
                return self.label(&title, body, bounds, p.ink, DT_WORDBREAK)
            }
            _ => {}
        }
        let state = SendMessageW(hwnd, BM_GETSTATE, WPARAM(0), LPARAM(0)).0 as u32;
        let enabled = IsWindowEnabled(hwnd).as_bool();
        let pressed = enabled && state & BST_PUSHED != 0;
        let hover = enabled && HOT.get().0 == id;
        if matches!(id, HOME | APPS | groups::PAGE | key_page::OPEN) {
            return self.navigation(id, &title, pressed, hover, focus(hwnd));
        }
        let check = matches!(id, LESS_RESIZE | CHECK_MINIMUM);
        let preset = matches!(id, key_page::NUMBERS | key_page::LETTERS);
        let primary =
            matches!(id, ADD | groups::SWITCH | key_page::SAVE) || (id == ALL && !BROAD.get());
        let selected = preset && key_page::selected(id);
        let quiet = matches!(id, EXIT | TRAY | TOGGLE);
        let w = self.sheet.width;
        let h = self.sheet.height;
        let bg = background(id, p);
        let (mut ink, mut fill, mut edge) = if !enabled {
            (p.disabled, bg, p.edge)
        } else if primary {
            (p.on, if p.high { p.focus } else { p.ink }, p.ink)
        } else if selected {
            (p.link, if p.high { p.paper } else { 0xe9f3fb }, p.focus)
        } else if check || quiet {
            (
                if quiet { p.quiet } else { p.ink },
                bg,
                if p.high { p.edge } else { bg },
            )
        } else {
            (
                if id == USE_TRIAL { p.link } else { p.ink },
                p.paper,
                p.edge,
            )
        };
        if pressed || hover {
            if p.high {
                ink = p.on;
                fill = p.focus;
                edge = p.edge;
            } else if primary {
                fill = if pressed { 0x0e344d } else { 0x244760 };
                edge = fill;
            } else {
                let danger = matches!(id, REMOVE | EXIT);
                ink = if danger { 0xa72c33 } else { p.link };
                edge = blend(p.paper, ink, if pressed { 0.7 } else { 0.44 });
                fill = blend(p.paper, ink, if pressed { 0.18 } else { 0.08 });
            }
        }
        let r = if preset { px(11) } else { px(9) };
        if focus(hwnd) {
            self.sheet.frame(
                bounds,
                r + px(3),
                if p.high { p.ink } else { p.focus },
                px(2),
                bg,
            );
        }
        let inner = inset(bounds, px(3));

        let top = if p.high || pressed {
            fill
        } else {
            blend(fill, p.paper, if primary { 0.08 } else { 0.2 })
        };
        if primary && !p.high && enabled {
            self.sheet.glass(inner, r, fill, 0.99);
        } else if !quiet || pressed || hover || p.high {
            self.sheet.solid(inner, r, edge);
            self.sheet.plate(inset(inner, 1), r - 1, top, fill);
        }
        let offset = if pressed { px(1) } else { 0 };
        if check {
            let box_ = [px(10), (h - px(18)) / 2 + offset, px(18), px(18)];
            if SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0 {
                self.tag(box_, BLUE, Mark::Check);
            } else {
                self.sheet.frame(
                    box_,
                    px(5),
                    if p.high { p.ink } else { 0x8b969e },
                    px(1),
                    p.paper,
                );
            }
            self.label(&title, body, [px(38), offset, w - px(46), h], ink, DT_LEFT);
        } else if preset {
            let (name, keys) = title.split_once("    ").unwrap_or((&title, ""));
            let mid = h / 2 + offset;
            self.label(
                name,
                lead,
                [px(18), mid - px(23), w - px(62), px(24)],
                ink,
                DT_LEFT,
            );
            self.label(
                keys,
                body,
                [px(18), mid + px(1), w - px(34), px(22)],
                ink,
                DT_LEFT,
            );
            if selected {
                self.tag(
                    [w - px(39), mid - px(13), px(22), px(22)],
                    BLUE,
                    Mark::Check,
                );
            }
        } else {
            let icon = match id {
                ADD => Some(Mark::Add),
                key_page::SAVE => Some(Mark::Check),
                ALL if !BROAD.get() => Some(Mark::Play),
                key_page::BACK => Some(Mark::Back),
                TOGGLE => Some(if ACTIVE.get() {
                    Mark::Pause
                } else {
                    Mark::Play
                }),
                TRAY => Some(Mark::Down),
                _ => None,
            };
            if let Some(glyph) = icon {
                let old = SelectObject(dc, body);
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &buf[..n], &mut size);
                SelectObject(dc, old);
                let x = ((w - size.cx - px(24)) / 2).max(px(5));
                self.sheet
                    .mark([x, (h - px(18)) / 2 + offset, px(18), px(18)], glyph, ink);
                self.label(
                    &title,
                    body,
                    [x + px(24), offset, w - x - px(28), h],
                    ink,
                    DT_LEFT,
                );
            } else {
                self.label(&title, body, [px(5), offset, w - px(10), h], ink, DT_CENTER);
            }
        }
    }
}
