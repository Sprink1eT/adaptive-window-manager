//! Roles only. No lookup by name, AutomationId, absolute position or application.
use crate::{
    model::*,
    native::Facts,
    predict::{Input, Zone},
};
use std::collections::HashMap;
pub struct Frozen {
    pub input: Input,
    cells: Vec<Vec<(Vec<i32>, i32)>>,
}
fn family(t: &Tree, i: usize) -> Option<(i32, usize)> {
    let n = &t.nodes[i];
    let parent = |roles: &[i32]| {
        t.lineage(i)
            .skip(1)
            .find(|&j| roles.contains(&t.nodes[j].role))
    };
    let r = match n.role {
        50019 => (1, parent(&[50018]).unwrap_or(n.parent)),
        50000 => match parent(&[50021]) {
            Some(p) => (2, p),
            None => (6, n.parent),
        },
        50035 => (3, parent(&[50034]).unwrap_or(n.parent)),
        50007 | 50029 => (4, parent(&[50008, 50028, 50036]).unwrap_or(n.parent)),
        _ if n.exp == 1 => (5, n.parent),
        _ => return None,
    };
    Some(r)
}
fn packed(r: Rect) -> [i32; 4] {
    [r.x, r.y, r.w, r.h]
}
fn bound(t: &Tree, s: [i32; 2], j: usize) -> [i32; 4] {
    for k in t.lineage(j) {
        let r = t.nodes[k].pos;
        if r.fits(s) {
            return packed(r);
        }
    }
    [0, 0, s[0], s[1]]
}
pub fn freeze(t: &Tree, s: [i32; 2], f: &Facts) -> Frozen {
    let mut buckets: Vec<((i32, usize), Vec<usize>)> = vec![];
    for (i, n) in t.nodes.iter().enumerate().skip(1) {
        if !n.visible(s) || n.id.is_empty() || t.cut {
            continue;
        }
        let Some(key) = family(t, i) else { continue };
        let found = buckets.iter_mut().find(|(a, v)| {
            if *a != key {
                return false;
            }
            if key.0 == 4 {
                return true;
            }
            let r = t.nodes[v[0]].pos;
            (r.y + r.h / 2 - n.pos.y - n.pos.h / 2).abs() <= r.h.min(n.pos.h) / 3
        });
        if let Some((_, v)) = found {
            v.push(i)
        } else {
            buckets.push((key, vec![i]))
        }
    }
    let mut cells = vec![];
    let mut areas = vec![];
    let mut pitch = -1;
    let mut rows = 0;
    for ((k, j), mut set) in buckets {
        if matches!(k, 1 | 6) && set.len() < 2 {
            continue;
        }
        if set.len() > 96 {
            continue;
        }
        set.sort_by_key(|i| {
            let r = t.nodes[*i].pos;
            (r.y, r.x)
        });
        let rects = set
            .iter()
            .map(|&i| packed(t.nodes[i].pos))
            .collect::<Vec<_>>();
        if k == 4 && rects.len() >= 2 {
            rows += 1;
            let step = rects[1][1] - rects[0][1];
            let uniform = rects
                .windows(2)
                .all(|r| r[1][1] - r[0][1] == step && r[0][3] == step && r[1][3] == step);
            if uniform && step >= 2 {
                pitch = step
            }
        }
        cells.push(
            set.iter()
                .map(|&i| (t.nodes[i].id.clone(), t.nodes[i].role))
                .collect(),
        );
        areas.push(Zone {
            kind: k,
            bound: bound(t, s, j),
            cells: rects,
        });
    }
    if rows != 1 {
        pitch = -1
    }
    Frozen {
        input: Input {
            size: s,
            scalar: [
                f.kind,
                f.size[0],
                f.size[1],
                f.n,
                f.pitch,
                f.header,
                f.page[0],
                f.range[0],
                f.page[1],
                f.scrolled as i32,
                pitch,
            ],
            cols: f.columns.clone(),
            areas,
        },
        cells,
    }
}
fn clip(t: &Tree, i: usize) -> bool {
    let r = t.nodes[i].pos;
    if !r.valid() {
        return false;
    }
    t.lineage(i).skip(1).any(|p| {
        let a = t.nodes[p].pos;
        a.valid() && (r.x < a.x || r.y < a.y || r.x + r.w > a.x + a.w || r.y + r.h > a.y + a.h)
    })
}
type Ids<'a> = HashMap<&'a [i32], usize>;
fn lookup(map: &Ids<'_>, key: &(Vec<i32>, i32), t: &Tree) -> Option<usize> {
    map.get(key.0.as_slice())
        .copied()
        .filter(|i| t.nodes[*i].role == key.1)
}
// Separate current visibility, ancestor bounds, expand state, and missing peers.
// Each bitmask can be replayed without exporting the runtime ids.
impl Frozen {
    pub fn points(&self, frame: usize, stable: &Tree, points: &Tree) {
        let a = stable.index();
        let b = points.index();
        for (g, keys) in self.cells.iter().enumerate() {
            if !keys.iter().any(|x| x.1 == 50000) {
                continue;
            }
            let mut records = vec![];
            for key in keys {
                let masks = lookup(&a, key, stable)
                    .zip(lookup(&b, key, points))
                    .filter(|&(i, j)| stable.nodes[i].equivalent(&points.nodes[j]))
                    .and_then(|(_, j)| points.hits.get(&j))
                    .copied()
                    .unwrap_or([0, 0]);
                records.push(format!("{},{}", masks[0], masks[1]));
            }
            println!("LAB HIT {frame} {g} {}", records.join(" "));
        }
    }
    pub fn publish(&self, frame: usize, s: [i32; 2], t: &Tree, local: &Tree, prior: Option<&Tree>) {
        let map = t.index();
        let partial = local.index();
        let last = prior.map(|p| p.index()).unwrap_or_default();
        for (g, keys) in self.cells.iter().enumerate() {
            let mut records = vec![];
            let (mut covered, mut equal, mut changed, mut local_changed) = (0, 0, 0, 0);
            for key in keys {
                let now = lookup(&map, key, t);
                let fast = lookup(&partial, key, local);
                let old = prior.and_then(|p| lookup(&last, key, p).map(|j| &p.nodes[j]));
                let cur = now.map(|i| &t.nodes[i]);
                let part = fast.map(|i| &local.nodes[i]);
                let diff = match (old, cur) {
                    (Some(a), Some(b)) => !a.equivalent(b),
                    (None, None) => false,
                    _ => prior.is_some(),
                };
                changed += diff as usize;
                if let Some(n) = part {
                    covered += 1;
                    if cur.is_some_and(|p| p.equivalent(n)) {
                        equal += 1;
                        local_changed += diff as usize
                    }
                }
                if let Some(i) = now {
                    let n = &t.nodes[i];
                    let r = n.pos;
                    let flags = 1
                        + 2 * i32::from(n.visible(s))
                        + 4 * i32::from(clip(t, i))
                        + 8 * i32::from(n.enabled == 1)
                        + 16 * i32::from(n.off == 1)
                        + 32 * i32::from(n.exp == 1)
                        + 64 * i32::from(n.exp == 0)
                        + 128 * i32::from(n.sel == 1);
                    records.push(format!("{flags},{},{},{},{}", r.x, r.y, r.w, r.h));
                } else {
                    records.push("0".to_string())
                }
            }
            println!(
                "LAB TRACE {frame} {g} {covered} {equal} {changed} {local_changed} {}",
                records.join(" ")
            );
        }
    }
}
pub fn compare(frame: usize, method: usize, reference: &Tree, b: &Tree) {
    let [n, m, both, same] = reference.agree(b);
    let seen = b.nodes.iter().filter(|v| v.relevant()).count();
    let certain = b.nodes.iter().filter(|v| v.ctl == 1).count();
    println!(
        "LAB READ {frame} {method} {} {} {} {} {} {n} {m} {both} {same} {seen} {certain}",
        b.us,
        b.nodes.len(),
        b.skips,
        b.cut as u8,
        b.nodes.iter().filter(|n| n.exp == 1).count()
    )
}
pub fn inventory(i: usize, t: &Tree, s: [i32; 2]) {
    let mut counts = std::collections::BTreeMap::new();
    for n in &t.nodes {
        if !(50000..=50040).contains(&n.role) {
            continue;
        }
        let c = counts.entry(n.role).or_insert([0; 3]);
        c[0] += 1;
        c[1] += usize::from(n.visible(s));
        c[2] += usize::from(!n.id.is_empty() && n.visible(s));
    }
    for (k, [a, b, c]) in counts {
        println!("LAB ROLE {i} {k} {a} {b} {c}")
    }
}
pub fn extra(frame: usize, t: &Tree, s: [i32; 2]) {
    let mut v = [0; 9];
    for n in &t.nodes {
        if n.id.is_empty() || !n.visible(s) {
            continue;
        }
        v[0] += 1;
        v[1] += i32::from(n.exp == 1);
        v[2] += i32::from(n.exp == 0);
        v[3] += i32::from(n.role == 50019);
        v[4] += i32::from(n.role == 50000);
        for a in 0..2 {
            v[5 + a] += i32::from(n.sc[a] == 1);
            v[7 + a] += i32::from((0..100_000).contains(&n.view[a]))
        }
    }
    println!("LAB SCENE {frame} {}", crate::predict::numbers(&v));
}
