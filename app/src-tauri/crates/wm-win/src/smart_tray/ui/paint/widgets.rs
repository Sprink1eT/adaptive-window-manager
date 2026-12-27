//! 每个可操作区域与原有 HWND 一致。行内文字分别裁切，程序名不能挤走状态或已认可的尺寸。
use super::*;

const GOOD: Color = 0x0a7268;
const PAUSED: Color = 0x8a5e2d;

fn px(n: i32) -> i32 {
    view().px(n)
}

fn focus(hwnd: HWND) -> bool {
    unsafe { GetFocus() == hwnd }
}

impl Page {
    pub(super) fn tag(&mut self, rect: Box4, color: Color, glyph: Mark) {
        let p = self.palette;
        let (start, end) = if p.high {
            (p.focus, p.focus)
        } else {
            (blend(color, p.paper, 0.12), color)
        };
        self.sheet.plate(rect, px(6), start, end);
        self.sheet.mark(inset(rect, px(1)), glyph, p.on);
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
                        0xd8ede9
                    } else if selected {
                        0xe5f3f0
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
                        0xc3ded9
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
                    ("本次试调", p.link, Mark::Check)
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
            groups::STATUS_ID if n <= 12 => {
                return self.label(&title, fonts()[1], bounds, p.ink, DT_LEFT)
            }
            groups::STATUS_ID => return self.label(&title, lead, bounds, p.ink, DT_WORDBREAK),
            BRAND => return self.label(&title, lead, bounds, p.ink, DT_LEFT),
            1 | 300 => return self.label(&title, fonts()[1], bounds, p.ink, DT_LEFT),
            301 => return self.label(&title, body, bounds, p.quiet, DT_LEFT),
            key_page::SUMMARY if self.shortcuts(dc) => return,
            key_page::SUMMARY => {
                return self.label(&title, fonts()[3], bounds, p.ink, DT_WORDBREAK)
            }
            17 | STATUS | key_page::STATUS => {
                return self.label(&title, body, bounds, p.quiet, DT_WORDBREAK)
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
        let light = motion::frame(id).filter(|_| enabled && !p.high);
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
            (p.on, if p.high { p.focus } else { p.link }, p.link)
        } else if selected {
            (p.link, if p.high { p.paper } else { 0xe0f0ed }, p.focus)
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
        if let Some(l) = light {
            if quiet || preset || (!primary && id == ALL) {
                let hot = if id == EXIT { 0xa72c33 } else { p.link };
                ink = blend(ink, hot, l.hover);
            }
        } else if pressed || hover {
            if p.high {
                ink = p.on;
                fill = p.focus;
                edge = p.edge;
            } else if primary {
                fill = if pressed { 0x064f49 } else { 0x09786e };
                edge = fill;
            } else {
                let danger = matches!(id, REMOVE | EXIT);
                ink = if danger { 0xa72c33 } else { p.link };
                edge = blend(p.paper, ink, if pressed { 0.7 } else { 0.44 });
                fill = blend(p.paper, ink, if pressed { 0.18 } else { 0.08 });
            }
        }
        let r = if preset { px(9) } else { px(7) };
        if focus(hwnd) {
            self.sheet.outline(
                bounds,
                r + px(3),
                px(2) as f32,
                if p.high { p.ink } else { p.focus },
            );
        }
        let plain = inset(bounds, px(3));
        let inner = light.map_or(plain, |l| l.compressed(plain, px(1)));

        let top = if p.high || (pressed && light.is_none()) {
            fill
        } else {
            blend(fill, p.paper, if primary { 0.055 } else { 0.2 })
        };
        if selected && enabled && !p.high {
            self.sheet.solid(inner, r, fill);
            self.sheet.glass(inner, r, 0xffffff, 0.15);
            self.sheet.outline(inner, r, view().scale as f32, p.link);
        } else if !quiet || ((pressed || hover) && light.is_none()) || p.high {
            self.sheet.solid(inner, r, edge);
            self.sheet.plate(inset(inner, 1), r - 1, top, fill);
        }
        let offset = if let Some(l) = light {
            if quiet {
                self.sheet
                    .glass_fade(inner, r, p.paper, 0.58, l.hover.max(l.pressure));
            }
            self.sheet.sheen(inner, r, l, primary);
            l.offset(px(1))
        } else if pressed {
            px(1)
        } else {
            0
        };
        if check {
            let box_ = [px(10), (h - px(18)) / 2 + offset, px(18), px(18)];
            if SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0 {
                self.tag(box_, p.link, Mark::Check);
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
                    p.link,
                    Mark::Check,
                );
            }
        } else {
            let icon = match id {
                ADD => Some(Mark::Add),
                key_page::SAVE => Some(Mark::Check),
                ALL if !BROAD.get() => Some(Mark::Fit),
                groups::SWITCH => Some(Mark::Stack),
                EXIT => Some(Mark::Exit),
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
                if quiet {
                    self.sheet.mark(
                        [px(23), (h - px(20)) / 2 + offset, px(20), px(20)],
                        glyph,
                        ink,
                    );
                    self.label(&title, body, [px(54), offset, w - px(58), h], ink, DT_LEFT);
                    return;
                }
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
