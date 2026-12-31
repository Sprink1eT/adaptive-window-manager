//! No process names, text, identifiers from the application, coordinates on the desktop or application rules.
use std::collections::{HashMap, HashSet};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn valid(self) -> bool {
        self.w > 0 && self.h > 0
    }
    pub fn inside(self, size: [i32; 2]) -> bool {
        self.valid()
            && self.x >= 0
            && self.y >= 0
            && self.x.saturating_add(self.w) <= size[0]
            && self.y.saturating_add(self.h) <= size[1]
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Node {
    pub parent: usize,
    pub role: i32,
    pub pos: Rect,
    pub ctl: i32,
    pub focus: i32,
    pub enabled: i32,
    pub selected: i32,
    pub invoke: i32,
    // Point witness is independent of tracking. 0 unknown, 1 self/descendant, 2 different.
    pub hit: u8,
    pub sc_known: i32,
    pub off: i32,
    pub exp: i32,
    pub scroll: i32,
    pub native: usize,
    pub id: Vec<i32>,
}
impl Node {
    pub fn framed(&self, s: [i32; 2]) -> bool {
        self.off == 0 && self.pos.inside(s)
    }
    pub fn same(&self, other: &Self) -> bool {
        self.role == other.role
            && self.pos == other.pos
            && self.off == other.off
            && self.exp == other.exp
            && self.ctl == other.ctl
            && self.enabled == other.enabled
            && self.selected == other.selected
            && self.focus == other.focus
            && self.invoke == other.invoke
            && self.sc_known == other.sc_known
            && self.scroll == other.scroll
            && self.native == other.native
    }
}
#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub skips: usize,
    pub cut: bool,
    pub ms: u128,
    pub audit: Vec<Audit>,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Child {
    pub pos: Rect,
    pub shown: bool,
    pub tid: u32,
}
pub type Children = HashMap<usize, Child>;
// Same-process native witnesses. They are never input to segmentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audit {
    pub handle: usize,
    pub kind: i32,
    pub count: i32,
    pub top: i32,
    pub page: i32,
    pub v: i32,
    pub h: i32,
    pub w: i32,
    pub ht: i32,
}
pub struct Pair {
    pub size: [i32; 2],
    pub trees: [Tree; 2],
    pub children: [Children; 2],
}

// Runtime IDs are meaningful only inside this bounded window lifetime.
// Do not publish the IDs, HWNDs or the dictionary.
pub fn unique(nodes: &[Node]) -> HashMap<&[i32], usize> {
    let mut map = HashMap::new();
    let mut dup = HashSet::new();
    for (i, n) in nodes.iter().enumerate().skip(1) {
        if !n.id.is_empty() && map.insert(n.id.as_slice(), i).is_some() {
            dup.insert(n.id.as_slice());
        }
    }
    for id in dup {
        map.remove(id);
    }
    map
}
pub fn strong(pair: &Pair) -> HashMap<&[i32], usize> {
    let [a, b] = &pair.trees;
    let mb = unique(&b.nodes);
    let mut ma = unique(&a.nodes);
    ma.retain(|id, &mut i| mb.get(id).is_some_and(|&j| a.nodes[i].same(&b.nodes[j])));
    ma
}
pub fn smaller(old: i32, new: i32) -> bool {
    new > 0 && old - new >= 8 && (old - new) as i64 * 10 >= old as i64
}

#[cfg(test)]
pub fn fake(roles: &[i32]) -> Vec<Node> {
    roles
        .iter()
        .enumerate()
        .map(|(i, &role)| Node {
            role,
            id: vec![i as i32],
            pos: Rect {
                x: i as i32 * 35,
                y: 0,
                w: 30,
                h: 20,
            },
            ctl: 1,
            exp: -1,
            ..Node::default()
        })
        .collect()
}

// For an unshrinkable starting width, fit an outward sweep in the
// remaining work area without moving the test window.
pub fn room(start: i32, after: i32, right_gap: i32) -> i32 {
    if start != after {
        start
    } else {
        start + (right_gap - 8).clamp(0, start / 3)
    }
}
#[cfg(test)]
mod range_test {
    use super::room;
    #[test]
    fn clamped_start() {
        assert_eq!(room(614, 614, 150), 756);
    }
    #[test]
    fn normal_start() {
        assert_eq!(room(812, 800, 150), 812);
    }
    #[test]
    fn no_room() {
        assert_eq!(room(700, 700, 7), 700);
    }
}
