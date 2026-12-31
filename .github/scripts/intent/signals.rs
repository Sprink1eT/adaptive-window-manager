//! The *only* data supplied to the independent predictor are seven small integers.
//! This module never receives a requested intervention or its result.
use crate::{model::*, native::Window};
use std::collections::{HashMap, HashSet};
pub struct Scan {
    pub tree: Tree,
    pub native: Window,
}
pub struct Sample {
    pub size: [i32; 2],
    pub a: Scan,
    pub b: Scan,
}
fn unique(ns: &[Node]) -> HashMap<&[i32], usize> {
    let mut m = HashMap::new();
    let mut duplicates = HashSet::new();
    for (i, u) in ns.iter().enumerate().skip(1) {
        if u.id.is_empty() {
            continue;
        }
        if m.insert(u.id.as_slice(), i).is_some() {
            duplicates.insert(u.id.as_slice());
        }
    }
    for key in duplicates {
        m.remove(key);
    }
    m
}
impl Sample {
    fn stable(&self) -> HashMap<&[i32], usize> {
        let (a, b) = (&self.a.tree.nodes, &self.b.tree.nodes);
        let mut ids = unique(a);
        let second = unique(b);
        ids.retain(|id, i| {
            second.get(id).is_some_and(|&j| {
                let (p, q) = (&a[*i], &b[j]);
                p.role == q.role
                    && p.focus == q.focus
                    && p.selected == q.selected
                    && p.off == q.off
                    && p.pos == q.pos
                    && p.enabled == q.enabled
                    && p.scroll == q.scroll
                    && role(a, *i) == role(b, j)
            })
        });
        ids
    }
    pub fn native(&self) -> Window {
        if self.a.native == self.b.native {
            self.a.native
        } else {
            Window::default()
        }
    }
    pub fn tabs(&self) -> usize {
        let ns = &self.a.tree.nodes;
        self.stable()
            .values()
            .filter(|&&i| ns[i].role == 50019 && ns[i].framed(self.size))
            .count()
    }
    fn focused(&self) -> i32 {
        let ns = &self.a.tree.nodes;
        let ids = self.stable();
        let mut items = ids
            .values()
            .filter(|&&i| ns[i].focus == 1 && ns[i].framed(self.size));
        let r = items.next().map_or(0, |&i| role(ns, i));
        if items.next().is_none() {
            r
        } else {
            0
        }
    }
    fn selected(&self) -> Option<&[i32]> {
        let ns = &self.a.tree.nodes;
        let ids = self.stable();
        let mut found = ids
            .values()
            .filter(|&&i| ns[i].role == 50019 && ns[i].selected == 1 && ns[i].framed(self.size));
        let i = *found.next()?;
        found.next().is_none().then_some(ns[i].id.as_slice())
    }
    fn cut(&self) -> bool {
        self.a.tree.cut || self.b.tree.cut
    }
    fn diff(&self, old: &Sample) -> (i32, i32, i32) {
        let mut u = 0;
        let mut w = 0;
        if let (Some(x), Some(y)) = (old.selected(), self.selected()) {
            if x != y {
                u |= 4;
            }
        }
        let ids = old.stable();
        for (id, i) in self.stable() {
            let Some(&j) = ids.get(id) else { continue };
            let (a, b) = (&old.a.tree.nodes[j], &self.a.tree.nodes[i]);
            if a.role != b.role || !a.framed(old.size) || !b.framed(self.size) {
                continue;
            }
            if a.focus == 0 && b.focus == 1 {
                match role(&self.a.tree.nodes, i) {
                    3 => u |= 4,
                    4 => u |= 8,
                    5 => u |= 16,
                    _ => (),
                }
            }
            for k in 0..2 {
                if a.scroll[k] >= 0 && b.scroll[k] >= 0 && a.scroll[k] != b.scroll[k] {
                    u |= 1 << k
                }
            }
        }
        let (a, b) = (old.native(), self.native());
        let mut gate = if self.cut() || old.cut() {
            2
        } else if self.size != old.size {
            1
        } else {
            0
        };
        if a.same(b) {
            for k in 0..2 {
                let (x, y) = (a.axis[k], b.axis[k]);
                if x.page != y.page || x.range != y.range {
                    gate = 1
                }
                if x.page > 0 && y.page > 0 && x.pos != y.pos {
                    w |= 1 << k
                }
            }
        } else if a.h != 0 || b.h != 0 {
            gate = 2
        }
        (u, w, gate)
    }
    pub fn publish(&self, old: Option<&Sample>, index: usize) {
        let ns = &self.a.tree.nodes;
        let focus = self.focused();
        let sel = self.selected().is_some() as i32;
        let (u, w, gate) = old.map_or((0, 0, 2), |p| self.diff(p));
        let n = self.native();
        let scope = match n.kind {
            1 => 6,
            2 => 4,
            _ => 0,
        };
        let channels = n.axis[0].usable() as i32 + 2 * n.axis[1].usable() as i32;
        println!("LAB OBS {focus} {sel} {u} {w} {scope} {gate} {channels}");
        let [x, y] = n.axis;
        println!(
            "LAB FRAME {index} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            self.size[0],
            self.size[1],
            ns.len(),
            self.b.tree.nodes.len(),
            self.a.tree.ms,
            self.b.tree.ms,
            self.a.tree.skips,
            self.b.tree.skips,
            self.cut() as i32,
            self.tabs(),
            ns.iter()
                .filter(|u| u.role == 50004 && u.framed(self.size))
                .count(),
            n.kind,
            x.page,
            x.range,
            y.page,
            y.range,
            self.stable().len()
        );
    }
}
