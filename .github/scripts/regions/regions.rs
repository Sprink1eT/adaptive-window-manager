//! A sees geometry only after inventory. B sees owner and role only.
//! C0 combines both at cold start. C cuts weak links with reproducible relative motion
//! in at least two distinct outbound width observations. Never use return data for fitting.
use crate::{model::*, units::*};
use std::collections::{BTreeMap, BTreeSet};
pub type Partition = Vec<usize>;
pub type History = Vec<Vec<([i32; 2], Option<Rect>)>>;
pub fn history(samples: &[Pair], units: &[Unit]) -> History {
    let base = &samples[0].trees[0].nodes;
    let mut out = vec![Vec::new(); units.len()];
    for q in samples
        .iter()
        .skip(2)
        .take(5)
        .filter(|p| p.size[0] < samples[0].size[0])
    {
        let ids = strong(q);
        for (k, u) in units.iter().enumerate() {
            let a = &base[u.i];
            let b = ids
                .get(a.id.as_slice())
                .map(|&j| &q.trees[0].nodes[j])
                .filter(|b| b.role == a.role && b.framed(q.size));
            out[k].push((q.size, b.map(|n| n.pos)));
        }
    }
    out
}
fn nearby(a: Rect, b: Rect) -> bool {
    fn axis(a: i32, w: i32, b: i32, z: i32) -> (i64, i64) {
        let gap = i64::from(a.max(b)) - (a as i64 + w as i64).min(b as i64 + z as i64);
        (gap, w.min(z) as i64)
    }
    let (x, w) = axis(a.x, a.w, b.x, b.w);
    let (y, h) = axis(a.y, a.h, b.y, b.h);
    let aligned = |g: i64, d: i64, o: i64, q: i64| {
        g >= -d / 3 && g <= (q * 4 / 5).clamp(10, 28) && -o * 3 >= q * 2
    };
    aligned(x, w, y, h) || aligned(y, h, x, w)
}
fn divergent(a: Rect, b: Rect, i: usize, j: usize, h: &History) -> bool {
    if h.is_empty() {
        return false;
    }
    let mut seen = BTreeSet::new();
    for ((size, x), (_, y)) in h[i].iter().zip(&h[j]) {
        if let (Some(x), Some(y)) = (x, y) {
            let delta = |a: i32, b: i32, x: i32, y: i32| {
                ((a as i64 - b as i64) - (x as i64 - y as i64)).abs()
            };
            if !nearby(*x, *y) && delta(a.x, b.x, x.x, y.x).max(delta(a.y, b.y, x.y, y.y)) >= 16 {
                seen.insert(size[0]);
            }
        }
    }
    seen.len() >= 2
}
fn component(n: usize, mut edge: impl FnMut(usize, usize) -> bool) -> Partition {
    let mut leader: Vec<usize> = (0..n).collect();
    fn root(a: &mut [usize], mut k: usize) -> usize {
        while a[k] != k {
            a[k] = a[a[k]];
            k = a[k];
        }
        k
    }
    for i in 0..n {
        for j in 0..i {
            if edge(i, j) {
                let a = root(&mut leader, i);
                let b = root(&mut leader, j);
                leader[a.max(b)] = a.min(b);
            }
        }
    }
    (0..n).map(|i| root(&mut leader, i)).collect()
}
fn compatible(a: Unit, b: Unit, ns: &[Node]) -> bool {
    domain(a.kind) == domain(b.kind)
        || (a.explicit
            && b.explicit
            && a.owner == b.owner
            && matches!(ns[a.owner].role, 50021 | 50040))
}
pub fn partitions(ns: &[Node], u: &[Unit], h: &History) -> [Partition; 4] {
    let p = |i: usize| ns[u[i].i].pos;
    let geo = component(u.len(), |i, j| nearby(p(i), p(j)));
    let tree = component(u.len(), |i, j| {
        u[i].owner == u[j].owner && compatible(u[i], u[j], ns)
    });
    let fusion = |calibrated: bool| {
        component(u.len(), |i, j| {
            let (a, b) = (u[i], u[j]);
            if !compatible(a, b, ns) {
                return false;
            }
            if a.explicit || b.explicit {
                return a.explicit && b.explicit && a.owner == b.owner;
            }
            // A field/content surface is its own work area without an explicit joint owner.
            if matches!(a.kind, Kind::Editor | Kind::Document | Kind::Disclosure) {
                return false;
            }
            nearby(p(i), p(j)) && !(calibrated && divergent(p(i), p(j), i, j, h))
        })
    };
    [geo, tree, fusion(false), fusion(true)]
}
pub fn groups(p: &Partition) -> BTreeMap<usize, Vec<usize>> {
    let mut m = BTreeMap::<usize, Vec<usize>>::new();
    for (i, &id) in p.iter().enumerate() {
        m.entry(id).or_default().push(i);
    }
    m
}
// Pairwise co-membership on common, currently framed identities, never accuracy.
pub fn consistency(before: &Partition, after: &Partition, common: &[(usize, usize)]) -> [usize; 3] {
    let mut r = [0; 3];
    for (k, &(i, j)) in common.iter().enumerate() {
        for &(a, b) in &common[..k] {
            match (before[i] == before[a], after[j] == after[b]) {
                (true, true) => r[0] += 1,
                (true, false) => r[1] += 1,
                (false, true) => r[2] += 1,
                _ => (),
            }
        }
    }
    r
}
