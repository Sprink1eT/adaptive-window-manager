//! 每组一个不激活的原生窗口，按组身份保留位置和输入状态，不对外序列化。
mod icon;
mod images;
mod layer;
mod layout;
mod menu;
mod paint;
mod resource;
mod ribbon;
mod surface;
use super::{desktop::Owned, Error, Host, SelectionHost};
use crate::monitor::{monotonic_ms, window_monitor_info};
use crate::selection::intent::Intent;
use crate::window_snapshot::{read_window_snapshot, FrameSource, WindowFrame, WindowState};
use layer::{Layer, Settings};
use layout::{Anchor, Place};
use paint::Class;
use ribbon::{Hit, Ribbon, Transition};
use surface::Surface;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::frame_geometry::Rect;
use wm_core::selection::{Group, GroupRevision, Groups, Target};

pub(super) struct Tabs {
    entries: Vec<Tab>,
    remembered: Vec<(wm_core::selection::GroupId, Anchor, Place)>,
    menu: Option<menu::Menu>,
    switch: Option<(GroupRevision, Transition, images::Images)>,
    class: Class,
}

#[derive(Default, PartialEq, Eq)]
struct Paint {
    private: Vec<bool>,
    current: Option<usize>,
    preview: Option<usize>,
    settings: Settings,
}

struct Tab {
    window: Owned,
    group: Group,
    anchor: Anchor,
    place: Place,
    bounds: Rect,
    paint: Paint,
    images: images::Images,
    layer: Option<Layer>,
    displayed: Ribbon,
    last_frame: Option<Ribbon>,
    transition: Option<Transition>,
    drawn: u32,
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
    fn index(&self, ribbon: &Ribbon, p: POINT) -> Option<Hit> {
        let r = self.bounds;
        let x = p.x.checked_sub(r.x)?;
        let y = p.y.checked_sub(r.y)?;
        ribbon.hit(x, y)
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
            || (msg.time.wrapping_sub(self.drawn) as i32) < 0
            || self.layer.is_none()
        {
            return None;
        }
        let hit = self.index(&self.displayed, msg.pt)?;
        // 系统时钟可能把绘制和点击记在同一个 tick。两帧命中不一致时宁可不动作。
        if self.index(&self.displayed, point) != Some(hit)
            || (msg.time == self.drawn
                && self
                    .last_frame
                    .as_ref()
                    .is_some_and(|prev| self.index(prev, msg.pt) != Some(hit)))
        {
            return None;
        }
        match (msg.message, hit) {
            (WM_RBUTTONDOWN, Hit::Member(index))
            | (WM_RBUTTONDOWN | WM_LBUTTONDOWN, Hit::Menu(index)) => {
                self.wheel = Wheel::default();
                self.open = Some(index);
            }
            (WM_LBUTTONDOWN, Hit::Member(index)) => {
                self.wheel = Wheel::default();
                return self.activation(index);
            }
            (WM_MOUSEWHEEL, Hit::Member(index)) => {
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
    fn sync(
        &mut self,
        group: &Group,
        private: Vec<bool>,
        settings: Settings,
        menu_open: bool,
        images_changed: bool,
    ) -> Result<(), Error> {
        let hover = self.hovered();
        let changed = self.group.revision != group.revision || self.paint.private != private;
        if changed || !hover {
            self.open = None;
            self.wheel = Wheel::default();
        }
        let same_members = self.group.members == group.members && self.paint.private == private;
        self.group = group.clone();
        let bounds = self.place.rect(hover, menu_open);
        let paint = Paint {
            current: group
                .members
                .iter()
                .position(|id| Some(*id) == group.current),
            private,
            preview: self.wheel.preview,
            settings,
        };
        let first = self.layer.is_none();
        let resized = self.bounds != bounds || self.displayed.edge != self.place.edge;
        if !changed && !first && !resized && self.paint == paint {
            return if images_changed {
                self.render(false)
            } else {
                self.advance()
            };
        }
        let selected = paint.preview.or(paint.current);
        if !settings.animate || self.place.folded || selected.is_none() {
            self.transition = None;
        } else if !first {
            self.transition = (same_members
                && !resized
                && self.displayed.selected.is_some()
                && self.displayed.selected != selected)
                .then(|| Transition {
                    start: monotonic_ms(),
                    from: self.displayed.clone(),
                });
        }
        if first || resized {
            self.layer = Some(Layer::new(bounds, self.place.folded && !hover)?);
        }
        self.bounds = bounds;
        self.paint = paint;
        self.render(true)?;
        self.shown = self.drawn;
        Ok(())
    }
    fn advance(&mut self) -> Result<(), Error> {
        if self.transition.is_some() && monotonic_ms() as u32 != self.drawn {
            self.render(false)?;
        }
        Ok(())
    }
    fn render(&mut self, show: bool) -> Result<(), Error> {
        let hwnd = self.window.live().ok_or(Error::Receiver)?;
        let r = self.bounds;
        let (length, thick) = if self.place.edge.vertical() {
            (r.height, r.width)
        } else {
            (r.width, r.height)
        };
        let p = &self.paint;
        let target = Ribbon::new(
            self.place.edge,
            self.place.folded && r != self.place.full,
            length,
            thick,
            p.private.len(),
            p.preview.or(p.current),
        );
        let now = monotonic_ms();
        let displayed = match &self.transition {
            Some(t) if now.saturating_sub(t.start) < Transition::DURATION => {
                t.frame(&target, now.saturating_sub(t.start))
            }
            _ => {
                self.transition = None;
                target
            }
        };
        self.layer.as_mut().ok_or(Error::Receiver)?.present(
            hwnd,
            r,
            Surface {
                ribbon: &displayed,
                contrast: p.settings.contrast,
                private: &p.private,
                icons: &self.images.icons,
            },
            show,
        )?;
        let previous = std::mem::replace(&mut self.displayed, displayed);
        self.last_frame = (!show).then_some(previous);
        self.drawn = monotonic_ms() as u32;
        Ok(())
    }
}

impl Tabs {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            entries: vec![],
            remembered: vec![],
            menu: None,
            switch: None,
            class: Class::register()?,
        })
    }
    pub fn close(&mut self) -> bool {
        let clean = self.withdraw().is_ok();
        self.class.close() && clean
    }

    pub fn animating(&self) -> bool {
        self.entries.iter().any(|tab| tab.transition.is_some())
    }
    pub fn advance(&mut self) -> Result<(), Error> {
        for tab in &mut self.entries {
            tab.advance()?;
        }
        Ok(())
    }
    /// 切换焦点会销毁旧签。只有本次已回读的同组新版本才能短暂接续宽度，不带走旧输入和窗口。
    pub fn after_switch(&mut self, g: &Groups) -> Result<(), Error> {
        let switch = self.entries.iter_mut().find_map(|tab| {
            let group = g
                .active()
                .iter()
                .find(|g| g.revision.id == tab.group.revision.id)?;
            if group.current.is_none()
                || group.current == tab.group.current
                || group.members != tab.group.members
                || tab.displayed.selected.is_none()
                || !tab.paint.settings.animate
                || tab.place.folded
            {
                return None;
            }
            // 滚轮预选 150ms 后提交时，原动效还未走完。不要从预选的终点重新播放。
            let transition = if tab.displayed.selected.map(|i| group.members[i]) == group.current {
                tab.transition.clone()?
            } else {
                Transition {
                    start: monotonic_ms(),
                    from: tab.displayed.clone(),
                }
            };
            Some((
                group.revision.clone(),
                transition,
                std::mem::take(&mut tab.images),
            ))
        });
        self.withdraw()?;
        self.switch = switch;
        Ok(())
    }
    pub fn withdraw(&mut self) -> Result<(), Error> {
        self.switch = None;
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
                    self.menu = menu::Menu::open(tab, index, msg.pt, &self.class)?;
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
        let settings = Settings::read();
        let mut switch = self.switch.take();
        let mut old = std::mem::take(&mut self.entries);
        let mut menu_attached = false;
        {
            let remembered = std::mem::take(&mut self.remembered);
            let mut pending = vec![];
            for group in g.active() {
                let Some(a) = anchor(host, group) else {
                    continue;
                };
                // 临时不可核实保持遮蔽；激活与移出都要重新验权。受保护成员无图标、无标题。
                let private = group
                    .members
                    .iter()
                    .map(|&id| !matches!(host.recheck(id),Target::Ordinary(found) if found==id))
                    .collect::<Vec<_>>();
                let tab = old
                    .iter()
                    .position(|t| t.group.revision.id == group.revision.id)
                    .map(|index| old.remove(index));
                let cached = remembered
                    .iter()
                    .find(|(id, old, _)| *id == group.revision.id && *old == a)
                    .map(|(_, _, place)| *place);
                // 只锁住同一组、同一锚点、同一隐私状态的贴签。换屏或失效后不能带走菜单。
                let menu_open = tab.is_some()
                    && self
                        .menu
                        .as_ref()
                        .is_some_and(|m| m.binds(group, a, &private));
                pending.push((group, a, private, tab, cached, menu_open));
            }
            // 悬停者先锁定，已有且几何未变者其次，最后才为新建或移动后的窗口找空位。
            pending.sort_by_key(|(_, a, _, tab, cached, menu_open)| match tab {
                None if cached.is_some() => 1,
                Some(t) if *menu_open || t.hovered() => 0,
                Some(t) if t.anchor == *a => 1,
                _ => 2,
            });
            let mut occupied = vec![];
            for (group, a, private, tab, cached, menu_open) in pending {
                let keep = tab
                    .as_ref()
                    .filter(|t| menu_open || t.hovered() || t.anchor == a);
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
                    let (transition, images) = if cached == Some(place)
                        && switch
                            .as_ref()
                            .is_some_and(|(stage, _, _)| stage == &group.revision)
                    {
                        switch
                            .take()
                            .map(|(_, t, icons)| (Some(t), icons))
                            .unwrap_or_default()
                    } else {
                        Default::default()
                    };
                    Tab {
                        window: self.class.create(WS_EX_LAYERED)?,
                        group: group.clone(),
                        anchor: a,
                        place,
                        bounds: place.full,
                        paint: Paint::default(),
                        layer: None,
                        displayed: Ribbon::default(),
                        last_frame: None,
                        transition,
                        images,
                        drawn: 0,
                        shown: 0,
                        open: None,
                        wheel: Wheel::default(),
                    }
                };
                let side = if settings.contrast.is_some() {
                    0
                } else {
                    (place.full.width.min(place.full.height) * 14 + 12) / 24
                };
                let updated = tab.images.sync(host, group, &private, side);
                tab.sync(group, private, settings, menu_open, updated)?;
                menu_attached |= menu_open;
                self.entries.push(tab);
            }
        }
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| !menu_attached || !menu.valid(g, &self.entries))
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
