use crate::{job::Target, model::*, platform::*, Result};
use std::{collections::HashSet, mem::size_of};
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub outer: Box4,
    pub frame: Box4,
    pub place: Placement,
    pub dpi: u32,
    pub mon: H,
    pub fg: H,
    pub focus: H,
    pub input: u32,
    pub level: u32,
}
impl State {
    pub fn size(&self) -> [i32; 2] {
        [self.frame[2] - self.frame[0], self.frame[3] - self.frame[1]]
    }
    pub fn window(&self) -> [i32; 2] {
        [self.outer[2] - self.outer[0], self.outer[3] - self.outer[1]]
    }
    pub fn baseline(&self, b: &State) -> bool {
        self.mon == b.mon
            && self.dpi == b.dpi
            && self.level == b.level
            && self.input == b.input
            && self.fg == b.fg
            && self.focus == b.focus
            && self.place.show == b.place.show
    }
}
impl Target {
    pub fn check(&self) -> Result<()> {
        unsafe {
            let mut belongs = 0;
            let (mut affinity, mut cloak) = (0, 0);
            ok(
                owner(self.h) == (self.pid, self.tid)
                    && self.tid != 0
                    && birth(self.process.0)? == self.born
                    && IsProcessInJob(self.process.0, self.job, &mut belongs) != 0
                    && belongs != 0,
                "identity",
            )?;
            ok(
                GetWindowDisplayAffinity(self.h, &mut affinity) != 0
                    && affinity == 0
                    && DwmGetWindowAttribute(self.h, 14, &mut cloak, 4) == 0
                    && cloak == 0,
                "affinity",
            )?;
            ok(
                IsWindowVisible(self.h) != 0
                    && IsWindowEnabled(self.h) != 0
                    && GetWindow(self.h, 4) == 0
                    && GetAncestor(self.h, 2) == self.h
                    && IsHungAppWindow(self.h) == 0,
                "interaction",
            )
        }
    }
    pub fn state(&self) -> Result<State> {
        unsafe {
            self.check()?;
            let level = peer(self.process.0)?;
            let mut g = Gui {
                size: size_of::<Gui>() as u32,
                ..Gui::default()
            };
            let mut last = [8, 0];
            ok(
                GetLastInputInfo(&mut last) != 0
                    && GetGUIThreadInfo(self.tid, &mut g) != 0
                    && g.flags & 0x1e == 0
                    && g.capture == 0
                    && g.mover == 0
                    && g.menu == 0,
                "busy",
            )?;
            let mut pl = Placement {
                len: size_of::<Placement>() as u32,
                ..Placement::default()
            };
            ok(
                GetWindowPlacement(self.h, &mut pl) != 0 && matches!(pl.show, 1 | 3),
                "unsupported-show",
            )?;
            let (mut frame, mut outer) = ([0; 4], [0; 4]);
            ok(
                GetWindowRect(self.h, &mut outer) != 0
                    && DwmGetWindowAttribute(self.h, 9, frame.as_mut_ptr(), 16) == 0,
                "geometry",
            )?;
            let s = State {
                outer,
                frame,
                place: pl,
                dpi: GetDpiForWindow(self.h),
                mon: MonitorFromWindow(self.h, 0),
                fg: GetForegroundWindow(),
                focus: g.focus,
                input: last[1],
                level,
            };
            ok(
                s.mon != 0
                    && s.dpi != 0
                    && s.fg != 0
                    && s.size()
                        .iter()
                        .chain(s.window().iter())
                        .all(|n| *n > 0 && *n <= 8192),
                "size",
            )?;
            self.check()?;
            Ok(s)
        }
    }
    pub fn room(&self, s: &State) -> Result<[i32; 2]> {
        ok(self.state()? == *s, "bounds-change")?;
        let mut data = [0; 10];
        data[0] = 40;
        ok(unsafe { GetMonitorInfoW(s.mon, &mut data) } != 0, "monitor")?;
        let [x, y, x2, y2] = [data[5], data[6], data[7], data[8]];
        // Maximized windows are inventory only. Keep showCmd unchanged.
        let can_resize = s.place.show == 1 && unsafe { GetWindowLongW(self.h, -16) } & 0x40000 != 0;
        println!(
            "LAB ROOM {} {} {} {} {} {} {}",
            x2 - x,
            y2 - y,
            s.frame[0] - x,
            s.frame[1] - y,
            x2 - s.frame[2],
            y2 - s.frame[3],
            can_resize as u8
        );
        // Keep the top-left fixed. A fit under a different position would be another experiment.
        if !can_resize || s.frame[0] < x || s.frame[1] < y || s.frame[2] > x2 || s.frame[3] > y2 {
            return Ok(s.size());
        }
        Ok([(x2 - s.frame[0]).min(8192), (y2 - s.frame[1]).min(8192)])
    }
    pub fn children(&self, base: &State) -> Result<Children> {
        unsafe {
            let mut pending = vec![GetWindow(self.h, 5)];
            let mut seen = HashSet::new();
            let mut out = Children::new();
            while let Some(h) = pending.pop() {
                if h == 0 {
                    continue;
                }
                ok(
                    seen.len() < 512 && seen.insert(h) && GetAncestor(h, 2) == self.h,
                    "child-tree",
                )?;
                pending.push(GetWindow(h, 2));
                let (pid, tid) = owner(h);
                if pid != self.pid || tid == 0 {
                    continue;
                }
                let mut pos = [0; 4];
                if GetWindowRect(h, &mut pos) == 0 || owner(h) != (pid, tid) {
                    continue;
                }
                pending.push(GetWindow(h, 5));
                let pos = Rect {
                    x: pos[0] - base.frame[0],
                    y: pos[1] - base.frame[1],
                    w: pos[2] - pos[0],
                    h: pos[3] - pos[1],
                };
                out.insert(
                    h,
                    Child {
                        pos,
                        shown: IsWindowVisible(h) != 0,
                        tid,
                    },
                );
            }
            Ok(out)
        }
    }
}
pub struct Undo<'a> {
    pub t: &'a Target,
    pub original: State,
    pub calls: u32,
    pub changed: u32,
    pub dirty: bool,
}
impl<'a> Undo<'a> {
    pub fn begin(t: &'a Target) -> Result<Self> {
        let original = t.state()?;
        pause(350);
        ok(original == t.state()?, "not-settled")?;
        println!(
            "LAB BEGIN {} {} {} {} {} {} {} {}",
            original.window()[0],
            original.window()[1],
            original.size()[0],
            original.size()[1],
            original.dpi,
            original.place.show,
            original.level,
            u8::from(original.fg == t.h)
        );
        Ok(Self {
            t,
            original,
            calls: 0,
            changed: 0,
            dirty: false,
        })
    }
    fn resize(&mut self, expected: State, wh: [i32; 2]) -> Result<State> {
        let pre = self.t.state()?;
        ok(
            pre == expected
                && pre.baseline(&self.original)
                && pre.outer[..2] == self.original.outer[..2],
            "before",
        )?;
        if wh == pre.window() {
            return Ok(pre);
        }
        ok(
            pre.place.show == 1 && self.original.place.show == 1,
            "read-only",
        )?;
        self.dirty = true;
        self.calls += 1;
        // SWP_NOMOVE | NOZORDER | NOACTIVATE | NOOWNERZORDER. Never synthesize input.
        ok(
            unsafe { SetWindowPos(self.t.h, 0, 0, 0, wh[0], wh[1], 0x216) } != 0,
            "resize",
        )?;
        pause(24);
        let after = self.t.state()?;
        ok(
            after.baseline(&self.original) && after.outer[..2] == pre.outer[..2],
            "after",
        )?;
        self.changed += u32::from(pre.window() != after.window());
        Ok(after)
    }
    pub fn once(&mut self, old: State, wh: [i32; 2]) -> Result<State> {
        let s = self.resize(old, wh)?;
        pause(340);
        ok(s == self.t.state()?, "not-stable")?;
        Ok(s)
    }
    pub fn ramp(&mut self, old: State, wh: [i32; 2]) -> Result<State> {
        let mut last = old;
        let begin = old.window();
        let steps = ((begin[0] - wh[0]).abs().max((begin[1] - wh[1]).abs()) + 31) / 32;
        for step in 1..=steps {
            let goal = std::array::from_fn(|i| begin[i] + (wh[i] - begin[i]) * step / steps);
            last = self.resize(last, goal)?;
        }
        pause(260);
        let now = self.t.state()?;
        ok(
            now.baseline(&self.original) && now.outer == last.outer,
            "settle",
        )?;
        Ok(now)
    }
    pub fn restore(&mut self) -> Result<()> {
        if self.dirty {
            let now = self.t.state()?;
            self.resize(now, self.original.window())?;
        }
        for _ in 0..5 {
            pause(170);
            let actual = self.t.state()?;
            ok(
                actual.baseline(&self.original)
                    && actual.outer == self.original.outer
                    && actual.frame == self.original.frame
                    && actual.place.rect == self.original.place.rect
                    && actual.place.show == self.original.place.show,
                "restore",
            )?;
        }
        self.dirty = false;
        Ok(())
    }
}
