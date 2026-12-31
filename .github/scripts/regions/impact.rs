//! One baseline identity has exactly one observation state at every point.
//! Orthogonal flags describe independent evidence. They are not additive "pain".
use crate::{model::*, units::*};
use std::collections::{HashMap, HashSet};
type Ids<'a> = HashMap<&'a [i32], usize>;
pub const FULL: u8 = 0;
pub const EDGE: u8 = 1;
pub const OFF: u8 = 2;
pub const GONE: u8 = 3;
pub const UNKNOWN: u8 = 4;
pub const FRAGMENT: u8 = 5;
pub const REBOUND: u8 = 6;
pub const HIDDEN: u8 = 7;

pub const WIDTH: u32 = 1;
pub const HEIGHT: u32 = 2;
pub const CLOSED: u32 = 4;
pub const ENABLED: u32 = 8;
pub const DISABLED: u32 = 16;
pub const SELECTED: u32 = 32;
pub const FOCUSED: u32 = 64;
pub const HIT: u32 = 128;
pub const CONFLICT: u32 = 256;
pub const INVOKE: u32 = 512;
pub const PARENT_CLOSED: u32 = 1024;
pub const EXPANDED: u32 = 2048;
pub const COLLAPSED: u32 = 4096;
pub const SCROLL_H: u32 = 8192;
pub const SCROLL_V: u32 = 16384;
pub const H_KNOWN: u32 = 32768;
pub const V_KNOWN: u32 = 65536;
pub const MOVED: u32 = 131072;
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub state: u8,
    pub w: i32,
    pub h: i32,
    pub flags: u32,
}
impl Cell {
    pub fn has(&self, mask: u32) -> bool {
        self.flags & mask != 0
    }
}
pub struct Scan<'a> {
    pub p: &'a Pair,
    pub strong: Ids<'a>,
    pub second: Ids<'a>,
    pub occurrence: HashSet<&'a [i32]>,
}
fn native(p: &Pair, key: usize) -> Option<&Child> {
    let a = p.children[0].get(&key)?;
    (p.children[1].get(&key) == Some(a)).then_some(a)
}
impl<'a> Scan<'a> {
    pub fn new(p: &'a Pair) -> Self {
        Self {
            p,
            strong: strong(p),
            second: unique(&p.trees[1].nodes),
            occurrence: p
                .trees
                .iter()
                .flat_map(|t| t.nodes.iter().map(|n| n.id.as_slice()))
                .collect(),
        }
    }
    pub fn lookup(&self, n: &Node) -> Option<usize> {
        self.strong
            .get(n.id.as_slice())
            .copied()
            .filter(|&j| self.p.trees[0].nodes[j].role == n.role)
    }
    pub fn cell(&self, base: &Pair, i: usize, unit: Option<&Unit>, ref_h: i32) -> Cell {
        let orig = &base.trees[0].nodes;
        let ns = &self.p.trees[0].nodes;
        let a = &orig[i];
        let mut c = Cell::default();
        if let Some(u) = unit.filter(|u| u.fold > 0) {
            let before = &orig[u.fold];
            if before.exp == 1 && self.lookup(before).is_some_and(|j| ns[j].exp == 0) {
                c.flags |= PARENT_CLOSED
            }
        }
        let hidden = native(base, a.native)
            .zip(native(self.p, a.native))
            .is_some_and(|(x, y)| x.shown && x.tid == y.tid && !y.shown);
        let key = a.id.as_slice();
        let Some(j) = self.lookup(a) else {
            c.state = if hidden {
                HIDDEN
            } else if self.occurrence.contains(key) || self.p.trees.iter().any(|t| t.cut) {
                UNKNOWN
            } else {
                GONE
            };
            return c;
        };
        let b = &ns[j];
        if let Some(u) = unit {
            // Veto ID recycling into another visible semantic owner. Vanishing
            // ancestor context for off-screen peers is recorded as such.
            if b.framed(self.p.size) {
                let same = crate::units::unit(ns, j).is_some_and(|v| {
                    let o = &orig[u.owner];
                    v.kind == u.kind
                        && (!u.explicit
                            || (v.explicit
                                && o.role == ns[v.owner].role
                                && (o.id.is_empty() || o.id == ns[v.owner].id)))
                });
                if !same {
                    c.state = REBOUND;
                    return c;
                }
            }
        }
        let q = b.pos;
        c.w = q.w;
        c.h = q.h;
        c.state = if hidden && b.framed(self.p.size) {
            UNKNOWN
        } else if hidden {
            HIDDEN
        } else if b.off == 1 {
            OFF
        } else if b.off != 0 || !q.valid() {
            UNKNOWN
        } else if !q.inside(self.p.size) {
            EDGE
        } else if ref_h > 0 && q.h < ref_h {
            FRAGMENT
        } else {
            FULL
        };
        let other = &self.p.trees[1].nodes[self.second[key]];
        for (yes, bit) in [
            (smaller(a.pos.w, q.w), WIDTH),
            (smaller(a.pos.h, q.h), HEIGHT),
            (a.exp == 1 && b.exp == 0, CLOSED),
            (b.exp == 1, EXPANDED),
            (b.exp == 0, COLLAPSED),
            (b.enabled == 1, ENABLED),
            (b.enabled == 0, DISABLED),
            (b.selected == 1, SELECTED),
            (b.focus == 1, FOCUSED),
            (b.hit == 1 && other.hit == 1, HIT),
            (b.hit == 2 && other.hit == 2, CONFLICT),
            (b.invoke == 1, INVOKE),
            (b.scroll & 1 != 0, SCROLL_H),
            (b.scroll & 2 != 0, SCROLL_V),
            (b.sc_known & 1 != 0, H_KNOWN),
            (b.sc_known & 2 != 0, V_KNOWN),
            (
                a.pos.x.abs_diff(q.x) >= 8 || a.pos.y.abs_diff(q.y) >= 8,
                MOVED,
            ),
        ] {
            if yes {
                c.flags |= bit;
            }
        }
        c
    }
}
// Use a majority repeated row height to reject a clipped baseline last row.
// Without consensus, each row is compared to its own height, not a global threshold.
pub fn row_reference(heights: &[i32]) -> i32 {
    heights
        .iter()
        .copied()
        .find(|&h| {
            heights.len() >= 2 && heights.iter().filter(|&&x| x == h).count() * 2 > heights.len()
        })
        .unwrap_or(0)
}
