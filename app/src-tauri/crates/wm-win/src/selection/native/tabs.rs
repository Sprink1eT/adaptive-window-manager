//! 每组一个不激活的原生窗口，按组身份保留位置和输入状态，不对外序列化。
mod layout;
mod menu;
mod paint;
use super::{desktop::Owned, Error, Host, SelectionHost};
use crate::monitor::{monotonic_ms, window_monitor_info};
use crate::selection::intent::Intent;
use crate::window_snapshot::{read_window_snapshot, FrameSource, WindowFrame, WindowState};
use layout::{Anchor, Place};
use paint::{Class, Paint};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::frame_geometry::Rect;
use wm_core::selection::{Group, Groups, Target};

pub(super) struct Tabs {
    entries: Vec<Tab>,
    remembered: Vec<(wm_core::selection::GroupId, Anchor, Place)>,
    menu: Option<menu::Menu>,
    class: Class,
}

struct Tab {
    window: Owned,
    group: Group,
    anchor: Anchor,
    place: Place,
    bounds: Rect,
    paint: Paint,
    shown: u32,
    open: Option<usize>,
    wheel: Wheel,
}

#[derive(Default)]
struct Wheel {
    delta: i32,
    preview: Option<usize>,
    due: u64,
}
impl Wheel {
    fn add(&mut self, delta: i32, current: usize, n: usize, now: u64) {
        self.delta += delta;
        let steps = self.delta / 120;
        self.delta %= 120;
        let start = self.preview.unwrap_or(current);
        let index = (start as i32 - steps).clamp(0, n as i32 - 1) as usize;
        self.preview = (index != current).then_some(index);
        self.due = now + 150;
    }
}

fn anchor(host: &Host, group: &Group) -> Option<Anchor> {
    let id = host.source.identity_for(group.members[0])?;
    if host.targets.as_ref().is_some_and(|t| !t.accepts(id)) {
        return None;
    }
    let snapshot = read_window_snapshot(id.hwnd()).ok()?;
    let WindowFrame::Current(frame) = snapshot.frame else {
        return None;
    };
    if snapshot.identity != id || frame.source != FrameSource::Dwm {
        return None;
    }
    let monitor = window_monitor_info(id.hwnd(), &id).ok()?;
    Some(Anchor {
        frame: frame.visible,
        work: monitor.work_area,
        maximized: snapshot.state == WindowState::Maximized,
        dpi: monitor.dpi?,
        count: group.members.len(),
    })
}

fn pointer() -> Option<(POINT, HWND)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point, unsafe { WindowFromPoint(point) }))
}

impl Tab {
    fn hovered(&self) -> bool {
        pointer().is_some_and(|(_, hwnd)| self.window.live() == Some(hwnd))
    }
    fn index(&self, p: POINT) -> Option<usize> {
        let r = self.bounds;
        let x = p.x.checked_sub(r.x)?;
        let y = p.y.checked_sub(r.y)?;
        if self.paint.line || x < 0 || y < 0 || x >= r.width || y >= r.height {
            return None;
        }
        let (length, along, cross, size) = if self.place.vertical {
            (r.height, y, x, r.width)
        } else {
            (r.width, x, y, r.height)
        };
        if !(3..size - 3).contains(&cross) {
            return None;
        }
        layout::hit(length, along, self.group.members.len())
    }
    fn activation(&self, index: usize) -> Option<Intent> {
        let mut intent = Intent::member(&self.group, index, false)?;
        intent.protection = Some(self.paint.private.clone());
        Some(intent)
    }
    fn input(&mut self, msg: &MSG) -> Option<Intent> {
        let hwnd = self.window.live()?;
        let (point, under) = pointer()?;
        // 不采信投递到旧地址、布局变化前或命中标签外的输入。
        if msg.hwnd != hwnd
            || under != hwnd
            || (msg.time.wrapping_sub(self.shown) as i32) <= 0
            || !paint::painted(hwnd)
        {
            return None;
        }
        let index = self.index(msg.pt)?;
        if self.index(point) != Some(index) {
            return None;
        }
        match msg.message {
            WM_RBUTTONDOWN => {
                self.wheel = Wheel::default();
                self.open = Some(index);
            }
            WM_LBUTTONDOWN => {
                self.wheel = Wheel::default();
                return self.activation(index);
            }
            WM_MOUSEWHEEL => {
                let current = self.paint.current.unwrap_or(index);
                self.wheel.add(
                    (msg.wParam.0 >> 16) as i16 as i32,
                    current,
                    self.group.members.len(),
                    monotonic_ms(),
                );
            }
            _ => {}
        }
        None
    }
    fn sync(&mut self, group: &Group, private: Vec<bool>) -> Result<(), Error> {
        let hover = self.hovered();
        let changed = self.group.revision != group.revision || self.paint.private != private;
        if changed || !hover {
            self.open = None;
            self.wheel = Wheel::default();
        }
        self.group = group.clone();
        let bounds = self.place.rect(hover);
        let paint = Paint {
            line: self.place.folded && !hover,
            vertical: self.place.vertical,
            current: group
                .members
                .iter()
                .position(|id| Some(*id) == group.current),
            private,
            menu: None,
            preview: self.wheel.preview,
        };
        let hwnd = self.window.live().ok_or(Error::Receiver)?;
        if changed || self.bounds != bounds || self.paint != paint || !paint::painted(hwnd) {
            paint::present(hwnd, bounds, &paint)?;
            self.bounds = bounds;
            self.paint = paint;
            self.shown = monotonic_ms() as u32;
        }
        Ok(())
    }
}

impl Tabs {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            entries: vec![],
            remembered: vec![],
            menu: None,
            class: Class::register()?,
        })
    }
    pub fn close(&mut self) -> bool {
        let clean = self.withdraw().is_ok();
        self.class.close() && clean
    }

    pub fn withdraw(&mut self) -> Result<(), Error> {
        let mut ok = self.close_menu();
        // 仅记可复用的几何，不保留旧输入/窗口或成员信息。重显不因换前台而跳位。
        if !self.entries.is_empty() {
            self.remembered = self
                .entries
                .iter()
                .map(|t| (t.group.revision.id.clone(), t.anchor, t.place))
                .collect();
        }
        for tab in &mut self.entries {
            ok &= tab.window.close();
        }
        self.entries.clear();
        if ok {
            Ok(())
        } else {
            Err(Error::Cleanup)
        }
    }
    pub fn discard_input(&mut self) -> Result<(), Error> {
        if !self.close_menu() {
            return Err(Error::Cleanup);
        }
        let now = monotonic_ms() as u32;
        for tab in &mut self.entries {
            tab.shown = now;
            tab.wheel = Wheel::default();
            tab.open = None;
        }
        Ok(())
    }
    fn close_menu(&mut self) -> bool {
        self.menu.take().is_none_or(|mut menu| menu.window.close())
    }
    pub fn due(&self) -> bool {
        self.entries
            .iter()
            .any(|tab| tab.wheel.due != 0 && monotonic_ms() >= tab.wheel.due)
    }
    pub fn input(&mut self, messages: &[MSG], g: &Groups) -> Result<Option<Intent>, Error> {
        if let Some(menu) = &mut self.menu {
            if messages.is_empty() {
                return Ok(None);
            }
            let (close, intent) = if messages.len() == 1 && menu.valid(g, &self.entries) {
                menu.click(&messages[0])?
            } else {
                (true, None)
            };
            if close && !self.close_menu() {
                return Err(Error::Cleanup);
            }
            return Ok(intent);
        }
        let intent = self.tab_input(messages);
        if let [msg] = messages {
            for tab in &mut self.entries {
                if let Some(index) = tab.open.take() {
                    self.menu = Some(menu::Menu::open(tab, index, msg.pt, &self.class)?);
                    break;
                }
            }
        }
        Ok(intent)
    }
    fn tab_input(&mut self, messages: &[MSG]) -> Option<Intent> {
        if messages.is_empty() {
            for tab in &mut self.entries {
                if tab.wheel.due != 0 && monotonic_ms() >= tab.wheel.due {
                    let wheel = std::mem::take(&mut tab.wheel);
                    if let Some(index) = wheel.preview.filter(|_| tab.hovered()) {
                        return tab.activation(index);
                    }
                }
            }
        }
        if messages.len() > 1 && !messages.iter().all(|m| m.message == WM_MOUSEWHEEL) {
            return None;
        }
        for msg in messages {
            if let Some(tab) = self
                .entries
                .iter_mut()
                .find(|t| t.window.live() == Some(msg.hwnd))
            {
                if let Some(intent) = tab.input(msg) {
                    return Some(intent);
                }
            }
        }
        None
    }
    pub fn sync(&mut self, g: &Groups, host: &mut Host) -> Result<(), Error> {
        let mut old = std::mem::take(&mut self.entries);
        {
            let remembered = std::mem::take(&mut self.remembered);
            let mut pending = vec![];
            for group in g.active() {
                let Some(a) = anchor(host, group) else {
                    continue;
                };
                // 临时不可核实保持遮蔽；激活与移出都要重新验权。无图标、无标题。
                let private = group
                    .members
                    .iter()
                    .map(|&id| !matches!(host.recheck(id),Target::Ordinary(found) if found==id))
                    .collect();
                let tab = old
                    .iter()
                    .position(|t| t.group.revision.id == group.revision.id)
                    .map(|index| old.remove(index));
                let cached = remembered
                    .iter()
                    .find(|(id, old, _)| *id == group.revision.id && *old == a)
                    .map(|(_, _, place)| *place);
                pending.push((group, a, private, tab, cached));
            }
            // 悬停者先锁定，已有且几何未变者其次，最后才为新建或移动后的窗口找空位。
            pending.sort_by_key(|(_, a, _, tab, cached)| match tab {
                None if cached.is_some() => 1,
                Some(t) if t.hovered() => 0,
                Some(t) if t.anchor == *a => 1,
                _ => 2,
            });
            let mut occupied = vec![];
            for (group, a, private, tab, cached) in pending {
                let keep = tab.as_ref().filter(|t| t.hovered() || t.anchor == a);
                let Some(place) = keep
                    .map(|t| t.place)
                    .or(cached)
                    .or_else(|| a.place(&occupied))
                else {
                    // 无合法空间只撤本组的标签和待定输入，不终止目录或影响其他组。
                    if let Some(t) = tab {
                        old.push(t);
                    }
                    continue;
                };
                occupied.push(place.full);
                let mut tab = if let Some(mut t) = tab {
                    if keep_position(&t, a) {
                        t.anchor = a;
                    }
                    t.place = place;
                    t
                } else {
                    Tab {
                        window: self.class.create()?,
                        group: group.clone(),
                        anchor: a,
                        place,
                        bounds: place.full,
                        paint: Paint::default(),
                        shown: 0,
                        open: None,
                        wheel: Wheel::default(),
                    }
                };
                tab.sync(group, private)?;
                self.entries.push(tab);
            }
        }
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| !menu.valid(g, &self.entries))
            && !self.close_menu()
        {
            return Err(Error::Cleanup);
        }
        for mut old in old {
            if !old.window.close() {
                return Err(Error::Cleanup);
            }
        }
        Ok(())
    }
}
fn keep_position(tab: &Tab, a: Anchor) -> bool {
    !tab.hovered() || tab.anchor == a
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_accumulates_stops_at_ends_and_delays_one_activation() {
        let mut w = Wheel::default();
        w.add(-60, 0, 3, 1);
        assert_eq!(w.preview, None);
        w.add(-60, 0, 3, 5);
        assert_eq!(w.preview, Some(1));
        w.add(-360, 0, 3, 9);
        assert_eq!((w.preview, w.due), (Some(2), 159));
        w.add(480, 0, 3, 20);
        assert_eq!(w.preview, None);
    }
}
