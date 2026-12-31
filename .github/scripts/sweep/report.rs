use crate::{matchers::*, model::*};
use std::collections::BTreeMap;
type Index<'a> = std::collections::HashMap<&'a [i32], usize>;
fn child(p: &Pair, h: usize) -> Option<&Child> {
    let a = p.children[0].get(&h)?;
    let b = p.children[1].get(&h)?;
    (a == b).then_some(a)
}
fn diff(a: &Node, b: &Node, s: [i32; 2]) -> u32 {
    let (p, q) = (a.pos, b.pos);
    let mut flags = 0;
    if b.framed(s) {
        if smaller(p.w, q.w) {
            flags |= 1;
        }
        if smaller(p.h, q.h) {
            flags |= 2;
        }
        if p.x.abs_diff(q.x) >= 8 || p.y.abs_diff(q.y) >= 8 {
            flags |= 128;
        }
    }
    if a.exp == 1 && b.exp == 0 {
        flags |= 4;
    }
    if b.off == 1 {
        flags |= 8;
    }
    if q.valid() && !q.inside(s) {
        flags |= 16;
    }
    if !q.valid() {
        flags |= 256;
    }
    if b.off < 0 {
        flags |= 512;
    }
    if a.exp == 0 && b.exp == 1 {
        flags |= 1024;
    }
    if b.scroll & !a.scroll != 0 {
        flags |= 2048;
    }
    flags
}
fn track(origin: &Pair, a: &Node, p: &Pair, m: &Index) -> String {
    let native = child(origin, a.native)
        .zip(child(p, a.native))
        .filter(|(r, t)| r.shown && r.tid == t.tid);
    let hides = native.is_some_and(|(_, t)| !t.shown);
    if let Some(&j) = m.get(a.id.as_slice()) {
        let b = &p.trees[0].nodes[j];
        if a.role != b.role {
            return "R".into();
        }
        let mut flags = diff(a, b, p.size);
        if hides {
            flags |= 32;
        }
        if let Some((r, t)) = native.filter(|(_, t)| t.shown && a.native == b.native) {
            let near = |x: Rect, y: Rect| x.w.abs_diff(y.w) <= 2 && x.h.abs_diff(y.h) <= 2;
            if near(r.pos, a.pos) && near(t.pos, b.pos) {
                flags |= 64;
            }
        }
        return format!("{},{},{},{}", b.pos.w, b.pos.h, flags, b.exp);
    }
    if hides {
        return "H".into();
    }
    if p.trees.iter().any(|t| t.nodes.iter().any(|n| n.id == a.id)) {
        return "U".into();
    }
    if p.trees.iter().any(|t| t.cut) {
        return "?".into();
    }
    "-".into()
}
fn compare(phase: usize, from: usize, p: &Pair, q: &Pair, ma: &Index, mb: &Index) {
    let (a, b) = (&p.trees[0].nodes, &q.trees[0].nodes);
    let ga = geometry(a, p.size, b, q.size);
    let sb = sequence(a, p.size, b, q.size);
    let mut counts = [0; 11]; // framed, common-id framed, then proposals/agree/conflict for A, B and intersection
    for (i, n) in a.iter().enumerate().skip(1) {
        if !n.framed(p.size) {
            continue;
        }
        counts[0] += 1;
        let truth = mb.get(n.id.as_slice()).copied().filter(|&j| {
            ma.get(n.id.as_slice()) == Some(&i) && b[j].role == n.role && b[j].framed(q.size)
        });
        counts[1] += truth.is_some() as i32;
        for (k, l) in [ga[i], sb[i], ga[i].filter(|j| sb[i] == Some(*j))]
            .into_iter()
            .enumerate()
        {
            if let Some(j) = l.filter(|&j| b[j].framed(q.size)) {
                counts[2 + 3 * k] += 1;
                if let Some(t) = truth {
                    counts[3 + 3 * k + (t != j) as usize] += 1;
                }
            }
        }
    }
    print!("LAB SCORE {from} {phase}");
    for n in counts {
        print!(" {n}");
    }
    println!();
}
pub fn report(points: &[Pair]) {
    let indices = points.iter().map(strong).collect::<Vec<_>>();
    let origin = &points[0];
    let ns = &origin.trees[0].nodes;
    for (i, p) in points.iter().enumerate() {
        let [a, b] = &p.trees;
        let mut roles = BTreeMap::<i32, (usize, i32, i32)>::new();
        let mut framed = 0;
        for (j, n) in a.nodes.iter().enumerate().skip(1) {
            if !n.framed(p.size) {
                continue;
            }
            framed += 1;
            if indices[i].get(n.id.as_slice()) != Some(&j) {
                continue;
            }
            let e = roles.entry(n.role).or_insert((0, i32::MAX, i32::MAX));
            e.0 += 1;
            e.1 = e.1.min(n.pos.w);
            e.2 = e.2.min(n.pos.h);
        }
        let mut win = [0usize; 6];
        for &h in origin.children[0].keys() {
            if let Some(r) = child(origin, h).filter(|c| c.shown) {
                win[0] += 1;
                if let Some(t) = child(p, h).filter(|t| t.tid == r.tid) {
                    win[1] += 1;
                    if !t.shown {
                        win[2] += 1;
                        continue;
                    }
                    win[3] += smaller(r.pos.w, t.pos.w) as usize;
                    win[4] += smaller(r.pos.h, t.pos.h) as usize;
                    win[5] += (!t.pos.inside(p.size)) as usize;
                }
            }
        }
        print!(
            "LAB READ {i} {} {} {} {} {} {} {} {} {} {}",
            a.nodes.len() - 1,
            b.nodes.len() - 1,
            framed,
            roles.values().map(|e| e.0).sum::<usize>(),
            a.ms,
            b.ms,
            a.skips,
            b.skips,
            a.cut as u8,
            b.cut as u8
        );
        for n in win {
            print!(" {n}");
        }
        println!();
        print!("LAB ROLES {i}");
        for (r, (n, w, h)) in roles {
            print!(" {r},{n},{w},{h}");
        }
        println!();
        if i > 0 {
            compare(i, 0, origin, p, &indices[0], &indices[i]);
        }
        if i > 1 {
            compare(i, i - 1, &points[i - 1], p, &indices[i - 1], &indices[i]);
        }
    }
    for (i, n) in ns.iter().enumerate().skip(1) {
        if !n.framed(origin.size) || indices[0].get(n.id.as_slice()) != Some(&i) {
            continue;
        }
        print!(
            "LAB TRACK {i} {} {} {} {}",
            n.role,
            ns[n.parent].role,
            n.ctl,
            (n.native != 0) as u8
        );
        for (p, m) in points.iter().zip(&indices) {
            print!(" {}", track(origin, n, p, m));
        }
        println!();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold() {
        assert!(!smaller(80, 73));
        assert!(smaller(80, 72));
        assert!(!smaller(100, 91));
        assert!(!smaller(80, 0));
    }
    #[test]
    fn motion_only() {
        let a = fake(&[0, 1])[1].clone();
        let mut b = a.clone();
        b.pos.x += 20;
        assert_eq!(diff(&a, &b, [400, 90]), 128);
    }
    #[test]
    fn clip_and_off_are_not_fold() {
        let a = fake(&[0, 1])[1].clone();
        let mut b = a.clone();
        b.pos.w = 20;
        b.off = 1;
        assert_eq!(diff(&a, &b, [40, 90]), 8 + 16);
    }
    #[test]
    fn collapse() {
        let mut a = fake(&[0, 1])[1].clone();
        a.exp = 1;
        let mut b = a.clone();
        b.exp = 0;
        assert_eq!(diff(&a, &b, [200, 90]), 4);
    }
    #[test]
    fn unstable_not_missing() {
        let a = fake(&[0, 1]);
        let mut b = a.clone();
        b[1].pos.w = 99;
        let p = Pair {
            size: [200, 90],
            trees: [
                Tree {
                    nodes: a,
                    ..Tree::default()
                },
                Tree {
                    nodes: b,
                    ..Tree::default()
                },
            ],
            children: Default::default(),
        };
        assert!(strong(&p).is_empty());
        assert_eq!(track(&p, &p.trees[0].nodes[1], &p, &strong(&p)), "U");
    }
}
