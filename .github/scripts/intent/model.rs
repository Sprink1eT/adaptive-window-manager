//! Internal, lifetime-bounded observations. No title, text, path, coordinates or IDs in output.
use std::collections::HashMap;
#[derive(Clone, Copy, PartialEq, Eq, Default)]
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
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Child {
    pub pos: Rect,
    pub shown: bool,
    pub tid: u32,
}
pub type Children = HashMap<usize, Child>;
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Node {
    pub parent: usize,
    pub role: i32,
    pub id: Vec<i32>,
    pub pos: Rect,
    pub off: i32,
    pub focus: i32,
    pub enabled: i32,
    pub selected: i32,
    pub scroll: [i32; 2],
}
impl Node {
    pub fn framed(&self, s: [i32; 2]) -> bool {
        self.off == 0 && self.pos.fits(s) && self.enabled == 1
    }
}
#[derive(Clone, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub skips: usize,
    pub cut: bool,
    pub ms: u128,
}
pub fn ancestors(ns: &[Node], start: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(Some(start), move |&j| {
        (j != 0).then(|| ns[j].parent).filter(|&k| k < j)
    })
}
pub fn role(ns: &[Node], i: usize) -> i32 {
    ancestors(ns, i)
        .find_map(|j| match ns[j].role {
            50019 | 50018 => Some(3),
            50004 => Some(4),
            50030 => Some(5),
            50007 | 50008 | 50023 | 50024 | 50028 | 50029 | 50036 => Some(6),
            50021 | 50040 => Some(7),
            _ => None,
        })
        .unwrap_or(0)
}
#[derive(Default, Clone, Copy)]
pub struct Outcome {
    pub attempted: i32,
    pub ack: i32,
    pub changed: i32,
}
impl Outcome {
    pub fn attempted(ack: bool, changed: bool) -> Self {
        Self {
            attempted: 1,
            ack: ack as i32,
            changed: changed as i32,
        }
    }
}
