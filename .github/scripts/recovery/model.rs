//! In-memory observations. Only numeric, window-relative evidence leaves this probe.
use std::collections::{HashMap, HashSet};
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn fits(self, s: [i32; 2]) -> bool {
        self.x >= 0
            && self.y >= 0
            && self.w > 0
            && self.h > 0
            && self.x.saturating_add(self.w) <= s[0]
            && self.y.saturating_add(self.h) <= s[1]
    }
    pub fn valid(self) -> bool {
        self.w > 0
            && self.h > 0
            && [self.x, self.y, self.w, self.h]
                .iter()
                .all(|v| v.unsigned_abs() <= 65535)
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Child {
    pub pos: Rect,
    pub shown: bool,
    pub tid: u32,
}
pub type Children = HashMap<usize, Child>;
#[derive(Clone, PartialEq, Eq)]
pub struct Node {
    pub parent: usize,
    pub role: i32,
    pub pos: Rect,
    pub id: Vec<i32>,
    pub off: i32,
    pub enabled: i32,
    pub ctl: i32,
    pub exp: i32,
    pub sel: i32,
    pub sc: [i32; 2],
    pub view: [i32; 2],
    pub toggle: i32,
    pub offset: [i32; 2],
    pub focus: i32,
    pub focusable: i32,
    pub invoke: i32,
    pub grid: [i32; 2],
    pub span: [i32; 2],
    pub foreign: bool,
}
impl Node {
    pub fn equivalent(&self, x: &Self) -> bool {
        self.role == x.role
            && self.pos == x.pos
            && self.off == x.off
            && self.enabled == x.enabled
            && self.exp == x.exp
            && self.sel == x.sel
            && self.sc == x.sc
            && self.view == x.view
            && self.toggle == x.toggle
            && self.ctl == x.ctl
            && self.foreign == x.foreign
            && self.focusable == x.focusable
            && self.invoke == x.invoke
            && self.offset == x.offset
            && self.focus == x.focus
            && self.grid == x.grid
            && self.span == x.span
    }
}
#[derive(Default, Clone)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub skips: usize,
    pub cut: bool,
    pub us: u128,
    pub points: HashMap<Vec<i32>, [u8; 2]>,
}
impl Tree {
    pub fn index(&self) -> HashMap<&[i32], usize> {
        let mut ids = HashMap::new();
        let mut dup = HashSet::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if !n.id.is_empty() && ids.insert(n.id.as_slice(), i).is_some() {
                dup.insert(n.id.as_slice());
            }
        }
        ids.retain(|id, _| !dup.contains(id));
        ids
    }
    pub fn consistent(&self, other: &Tree) -> Self {
        let own = self.index();
        let oi = other.index();
        let mut t = self.clone();
        for (i, n) in t.nodes.iter_mut().enumerate() {
            if own.get(n.id.as_slice()) != Some(&i)
                || !oi.get(n.id.as_slice()).is_some_and(|&j| {
                    let b = &other.nodes[j];
                    n.equivalent(b)
                        && self.nodes[n.parent].role == other.nodes[b.parent].role
                        && self.nodes[n.parent].id == other.nodes[b.parent].id
                })
            {
                n.id.clear()
            }
        }
        t.cut |= other.cut;
        t.skips = t.skips.max(other.skips);
        t
    }
}
