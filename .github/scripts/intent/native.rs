//! Only standard report lists and multiline EDIT inside our verified disposable process.
//! No text, messages containing pointers or input injection. Scroll positions never leave memory.
use crate::{desktop::State, job::Target, model::Outcome, platform::*, Result};
#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(h: H, s: *mut u16, n: i32) -> i32;
    fn GetWindowLongW(h: H, key: i32) -> i32;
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
fn kind(h: H) -> u8 {
    let mut s = [0u16; 80];
    let n = unsafe { GetClassNameW(h, s.as_mut_ptr(), 80) };
    if !(1..80).contains(&n) {
        return 0;
    }
    let style = unsafe { GetWindowLongW(h, -16) };
    match String::from_utf16_lossy(&s[..n as usize])
        .to_ascii_lowercase()
        .as_str()
    {
        "syslistview32" if style & 3 == 1 => 1,
        "edit" if style & 0x24 == 4 => 2, // ES_MULTILINE, exclude ES_PASSWORD
        _ => 0,
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Axis {
    pub pos: i32,
    pub page: i32,
    pub range: i32,
}
impl Axis {
    pub fn usable(self) -> bool {
        self.page > 0 && self.page < self.range
    }
}
fn scroll(h: H, k: i32) -> Axis {
    let mut a = [28, 7, 0, 0, 0, 0, 0];
    if unsafe { GetScrollInfo(h, k, &mut a) } == 0 || a[4] <= 0 || a[3] < a[2] {
        return Axis::default();
    }
    Axis {
        pos: a[5] - a[2],
        page: a[4],
        range: a[3].saturating_sub(a[2]).saturating_add(1),
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub h: H,
    pub tid: u32,
    pub kind: u8,
    pub axis: [Axis; 2],
}
impl Window {
    fn valid(&self, t: &Target) -> bool {
        self.h != 0
            && owner(self.h) == (t.pid, self.tid)
            && unsafe {
                GetAncestor(self.h, 2) == t.h
                    && IsWindowVisible(self.h) != 0
                    && IsWindowEnabled(self.h) != 0
            }
            && kind(self.h) == self.kind
    }
    pub fn sample(t: &Target, state: &State) -> Result<Self> {
        let children = t.children(state)?;
        let mut iter = children.iter().filter_map(|(&h, c)| {
            if !c.shown || !c.pos.fits(state.size()) {
                return None;
            }
            let k = kind(h);
            if k == 0 {
                return None;
            }
            let w = Self {
                h,
                tid: c.tid,
                kind: k,
                axis: [scroll(h, 0), scroll(h, 1)],
            };
            w.valid(t).then_some(w)
        });
        let first = iter.next().unwrap_or_default();
        Ok(if iter.next().is_none() {
            first
        } else {
            Self::default()
        })
    }
    pub fn axes(self) -> bool {
        self.axis.iter().all(|a| a.usable())
    }
    pub fn same(self, b: Self) -> bool {
        self.h != 0 && self.h == b.h && self.tid == b.tid && self.kind == b.kind
    }
    pub fn drive(self, k: usize, t: &Target, state: State) -> Result<Outcome> {
        ok(t.state()? == state && state.fg == t.h, "native-guard")?;
        if !self.valid(t) || !self.axis[k].usable() {
            return Ok(Outcome::default());
        }
        let a = scroll(self.h, k as i32);
        if a != self.axis[k] {
            return Ok(Outcome::default());
        }
        let dir = if a.pos > (a.range - a.page) / 2 {
            -1
        } else {
            1
        };
        let amount = if self.kind == 1 {
            if k == 0 {
                43
            } else {
                57
            }
        } else if k == 0 {
            6
        } else {
            3
        };
        let mut v = 0;
        let (dx, dy) = if k == 0 {
            (dir * amount, 0)
        } else {
            (0, dir * amount)
        };
        let msg = if self.kind == 1 { 0x1014 } else { 0xb6 }; // LVM_SCROLL, EM_LINESCROLL
        ok(self.valid(t) && t.state()? == state, "native-before")?;
        let r = unsafe {
            SendMessageTimeoutW(
                self.h,
                msg,
                dx as isize as usize,
                dy as isize,
                0x23,
                160,
                &mut v,
            )
        };
        pause(125);
        ok(self.valid(t) && t.state()? == state, "native-after")?;
        let b = scroll(self.h, k as i32);
        let changed = b.usable() && a.page == b.page && a.range == b.range && a.pos != b.pos;
        Ok(Outcome::attempted(r != 0 && v != 0, changed))
    }
}
