//! Only scalar messages to allowlisted standard controls of this run. Never pass
//! a pointer into another process. There is deliberately no rich edit fallback.
use crate::{desktop::State, job::Target, model::*, platform::*, Result};
use std::time::{Duration, Instant};
#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(h: H, name: *mut u16, n: i32) -> i32;
    fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    fn GetClientRect(h: H, r: *mut Box4) -> i32;
    fn GetScrollInfo(h: H, k: i32, a: *mut [i32; 7]) -> i32;
    fn SendMessageTimeoutW(
        h: H,
        msg: u32,
        w: H,
        l: isize,
        flags: u32,
        ms: u32,
        out: *mut H,
    ) -> isize;
}
fn kind(h: H) -> i32 {
    let mut s = [0u16; 80];
    let n = unsafe { GetClassNameW(h, s.as_mut_ptr(), 80) };
    if !(1..80).contains(&n) {
        return 0;
    }
    let flags = unsafe { GetWindowLongW(h, -16) };
    match String::from_utf16_lossy(&s[..n as usize])
        .to_ascii_lowercase()
        .as_str()
    {
        "syslistview32" if flags & 3 == 1 => 1,
        "edit" if flags & 0x24 == 4 => 2,
        "sysheader32" => 3,
        "toolbarwindow32" => 4,
        "systabcontrol32" => 5,
        _ => 0,
    }
}
struct Scalar<'a> {
    h: H,
    t: &'a Target,
    tid: u32,
    k: i32,
    start: Instant,
}
impl Scalar<'_> {
    fn valid(&self) -> bool {
        owner(self.h) == (self.t.pid, self.tid)
            && kind(self.h) == self.k
            && unsafe { GetAncestor(self.h, 2) == self.t.h && IsWindowVisible(self.h) != 0 }
    }
    fn read(&self, msg: u32, w: usize, l: isize) -> Option<usize> {
        if !self.valid() || self.start.elapsed() > Duration::from_millis(380) {
            return None;
        }
        let mut v = 0;
        (unsafe { SendMessageTimeoutW(self.h, msg, w, l, 0x23, 42, &mut v) } != 0 && self.valid())
            .then_some(v)
    }
    fn get(&self, msg: u32, w: usize) -> i32 {
        self.read(msg, w, 0)
            .filter(|v| *v <= 1_000_000)
            .map_or(-1, |v| v as i32)
    }
    // Only for a verified non-password, multiline Win32 Edit. Never obtain the value.
    fn pitch(&self) -> i32 {
        let row = |i| {
            let v = self.get(0xbb, i); // EM_LINEINDEX
            if v < 0 {
                return None;
            }
            let xy = self.read(0xd6, v as usize, 0)?; // EM_POSFROMCHAR
            (xy as u32 != u32::MAX).then_some(((xy >> 16) as i16) as i32)
        };
        row(0)
            .zip(row(1))
            .map(|(a, b)| b - a)
            .filter(|v| (2..=512).contains(v))
            .unwrap_or(-1)
    }
}
fn axis(h: H, k: i32) -> [i32; 3] {
    let mut a = [28, 7, 0, 0, 0, 0, 0];
    if unsafe { GetScrollInfo(h, k, &mut a) } == 0 || a[3] < a[2] || a[4] <= 0 {
        return [-1; 3];
    }
    [
        a[4],
        a[3].saturating_sub(a[2]).saturating_add(1),
        a[5].saturating_sub(a[2]),
    ]
}
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Facts {
    pub h: H,
    pub tid: u32,
    pub kind: i32,
    pub size: [i32; 2],
    pub n: i32,
    pub capacity: i32,
    pub page: [i32; 2],
    pub range: [i32; 2],
    pub pitch: i32,
    pub header: i32,
    pub columns: Vec<i32>,
    pub scrolled: bool,
}
impl Facts {
    pub fn scrollbar(&self, t: &Target, dpi: u32) -> [i32; 5] {
        let ctrl = Scalar {
            h: self.h,
            t,
            tid: self.tid,
            k: self.kind,
            start: Instant::now(),
        };
        if self.kind == 0 || !ctrl.valid() {
            return [-1; 5];
        }
        let flags = unsafe { GetWindowLongW(self.h, -16) };
        let indent = if self.kind == 2 {
            ctrl.read(0xd4, 0, 0)
                .map_or(-1, |x| ((x & 65535) + ((x >> 16) & 65535)) as i32)
        } else {
            0
        };
        [
            (flags >> 20) & 1,
            (flags >> 21) & 1,
            unsafe { GetSystemMetricsForDpi(2, dpi) },
            unsafe { GetSystemMetricsForDpi(3, dpi) },
            indent,
        ]
    }
}
fn widths(t: &Target, ctrl: &Scalar, children: &Children) -> (Vec<i32>, i32) {
    let unknown = || (vec![], -1);
    let Some(h) = ctrl.read(0x101f, 0, 0) else {
        return unknown();
    };
    let Some(c) = children.get(&h) else {
        return unknown();
    };
    if kind(h) != 3 || !c.shown || !c.pos.valid() {
        return unknown();
    }
    let header = Scalar {
        h,
        t,
        k: 3,
        tid: c.tid,
        start: ctrl.start,
    };
    let n = header.get(0x1200, 0);
    if !(1..=48).contains(&n) {
        return unknown();
    }
    let mut out = vec![];
    let mut seen = 0u64;
    for j in 0..n {
        let ix = header.get(0x120f, j as usize);
        if !(0..n).contains(&ix) || (seen >> ix) & 1 != 0 {
            return unknown();
        }
        seen |= 1 << ix;
        let w = ctrl.get(0x101d, ix as usize);
        if !(0..=65535).contains(&w) {
            return unknown();
        }
        out.push(w)
    }
    (out, c.pos.h)
}
pub fn read(t: &Target, state: State, emit: Option<usize>) -> Result<Facts> {
    let now = Instant::now();
    ok(t.state()? == state, "native-before")?;
    let children = t.children(&state)?;
    let mut controls = Vec::new();
    let mut extras = Vec::new();
    for (&h, c) in &children {
        if !c.shown || !c.pos.fits(state.size()) {
            continue;
        }
        let k = kind(h);
        if !matches!(k, 1 | 2 | 4 | 5) {
            continue;
        }
        let ctrl = Scalar {
            h,
            t,
            k,
            tid: c.tid,
            start: now,
        };
        let mut rect = [0; 4];
        if !ctrl.valid() || unsafe { GetClientRect(h, &mut rect) } == 0 {
            continue;
        }
        if k >= 4 {
            let (count, rows) = if k == 4 {
                (ctrl.get(0x418, 0), ctrl.get(0x428, 0))
            } else {
                (ctrl.get(0x1304, 0), ctrl.get(0x132c, 0))
            };
            extras.push((k, rect[2], rect[3], count, rows));
            continue;
        }
        let (n, capacity, pitch, cols, head) = if k == 1 {
            let (cols, head) = widths(t, &ctrl, &children);
            (ctrl.get(0x1004, 0), ctrl.get(0x1028, 0), -1, cols, head)
        } else {
            (ctrl.get(0xba, 0), -1, ctrl.pitch(), vec![], -1)
        };
        let [x, rx, sx] = axis(h, 0);
        let [y, ry, sy] = axis(h, 1);
        if ctrl.valid() {
            controls.push(Facts {
                h,
                tid: c.tid,
                kind: k,
                size: [rect[2], rect[3]],
                n,
                capacity,
                page: [x, y],
                range: [rx, ry],
                pitch,
                header: head,
                columns: cols,
                scrolled: sx > 0 || sy > 0,
            })
        }
    }
    ok(t.state()? == state, "native-after")?;
    let v = if controls.len() == 1 {
        controls.pop().unwrap()
    } else {
        Facts::default()
    };
    if let Some(i) = emit {
        extras.sort_unstable();
        for (k, w, h, c, r) in extras {
            println!("LAB AUX {i} {k} {w} {h} {c} {r}")
        }
    }
    Ok(v)
}

// A cheap, independent hypothesis. Only a standard horizontal bar at origin,
// whose published page equals the physical client width, can suggest a gap.
// Row units, empty bars, ambiguity and custom tracks remain unknown.
#[derive(Clone, Copy, PartialEq)]
pub struct Source {
    h: H,
    tid: u32,
    pub gap: i32,
    need: i32,
}
pub fn rails(t: &Target, s: State, limit: [i32; 2], i: usize) -> Result<Option<Source>> {
    let begin = Instant::now();
    ok(t.state()? == s, "rail-before")?;
    let children = t.children(&s)?;
    let mut rows = Vec::new();
    let mut gaps = Vec::new();
    for (h, c) in children {
        if !c.shown || !c.pos.fits(s.size()) {
            continue;
        }
        if owner(h) != (t.pid, c.tid) || unsafe { GetAncestor(h, 2) } != t.h {
            return Err("rail-owner");
        }
        if unsafe { GetWindowLongW(h, -16) } & 0x100000 == 0 {
            continue;
        }
        let mut rect = [0; 4];
        if unsafe { GetClientRect(h, &mut rect) } == 0 {
            continue;
        }
        let [page, range, pos] = axis(h, 0);
        if owner(h) != (t.pid, c.tid) || unsafe { GetAncestor(h, 2) } != t.h {
            return Err("rail-race");
        }
        if page <= 0 || range <= 0 {
            continue;
        }
        rows.push([
            c.pos.x, c.pos.y, c.pos.w, c.pos.h, rect[2], rect[3], page, range, pos,
        ]);
        if pos == 0 && page == rect[2] && range > page && range - page <= limit[0] - s.size()[0] {
            gaps.push(Source {
                h,
                tid: c.tid,
                gap: range - page,
                need: range,
            })
        }
    }
    ok(t.state()? == s, "rail-after")?;
    let cost = begin.elapsed().as_micros();
    rows.sort_unstable();
    for [x, y, w, h, cw, ch, p, n, at] in rows {
        println!("LAB RAIL {i} {x} {y} {w} {h} {cw} {ch} {p} {n} {at}");
    }
    let dx = if gaps.len() == 1 { gaps[0].gap } else { 0 };
    println!("LAB LIGHT {i} {} {dx} {cost}", gaps.len());
    Ok((dx > 0).then(|| gaps[0]))
}
impl Source {
    // Follow the original child even when the bar itself has gone away.
    pub fn witness(&self, t: &Target, s: State) -> Result<[i32; 5]> {
        let children = t.children(&s)?;
        let h = self.h;
        let c = children.get(&h).ok_or("source-gone")?;
        ok(
            c.shown
                && c.tid == self.tid
                && owner(h) == (t.pid, c.tid)
                && unsafe { GetAncestor(h, 2) } == t.h,
            "source",
        )?;
        let mut rc = [0; 4];
        ok(unsafe { GetClientRect(h, &mut rc) } != 0, "client")?;
        let active = i32::from(unsafe { GetWindowLongW(h, -16) } & 0x100000 != 0);
        let [page, range, _] = axis(h, 0);
        ok(
            owner(h) == (t.pid, c.tid) && unsafe { GetAncestor(h, 2) } == t.h && t.state()? == s,
            "source-changed",
        )?;
        Ok([self.need, rc[2], active, page, range])
    }
}
