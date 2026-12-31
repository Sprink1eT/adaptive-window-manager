//! One anonymous snapshot per process. No API, application or widget identifiers.
//! Input: width height, then local index, parent index, equality token, x, y, w, h.
//! Tokens are reassigned by first occurrence in each snapshot. Small output is numeric.
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
};

#[derive(Debug, Clone, Copy)]
struct Node {
    idx: i64,
    parent: i64,
    tag: i64,
    r: [i64; 4],
}
impl Node {
    fn at(&self, axis: usize) -> i64 {
        self.r[axis]
    }
    fn len(&self, axis: usize) -> i64 {
        self.r[axis + 2]
    }
    fn mid2(&self, axis: usize) -> i64 {
        2 * self.at(axis) + self.len(axis)
    }
}
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    score: i64,
    span: i64,
    axis: usize,
    min: i64,
    max: i64,
    ids: Vec<i64>,
}
fn groups(ns: &[Node], dims: [i64; 2]) -> Vec<Group> {
    let mut sets: BTreeMap<_, Vec<Node>> = BTreeMap::new();
    for &n in ns {
        sets.entry((n.parent, n.tag)).or_default().push(n);
    }
    let mut out = BTreeSet::new();
    for set in sets.values() {
        for axis in 0..2 {
            let cross = 1 - axis;
            for seed in set {
                let mut v: Vec<_> = set
                    .iter()
                    .filter(|b| {
                        (seed.mid2(cross) - b.mid2(cross)).abs()
                            <= seed.len(cross).min(b.len(cross)) / 2
                    })
                    .collect();
                if v.len() < 2 {
                    continue;
                }
                v.sort_by_key(|b| b.at(axis));
                // Reject overlays; allow modest visual overlap between neighbours.
                if v.windows(2).any(|p| {
                    let (a, b) = (p[0], p[1]);
                    3 * (a.at(axis) + a.len(axis) - b.at(axis)) > a.len(axis).min(b.len(axis))
                }) {
                    continue;
                }
                let last = v.last().unwrap();
                let span = last.at(axis) + last.len(axis) - v[0].at(axis);
                let filled = v.iter().map(|b| b.len(axis)).sum::<i64>().min(span);
                let min = v.iter().map(|b| b.len(axis)).min().unwrap();
                let max = v.iter().map(|b| b.len(axis)).max().unwrap();
                // Prefer wide coverage, low empty space and more than two items.
                let score = 10000 * (filled + span) * (v.len().min(4) as i64) / (8 * dims[axis]);
                out.insert(Group {
                    score,
                    span,
                    axis,
                    min,
                    max,
                    ids: v.iter().map(|b| b.idx).collect(),
                });
            }
        }
    }
    let mut ranked = Vec::new();
    let mut used = BTreeSet::new();
    for g in out.into_iter().rev() {
        if g.ids.iter().any(|i| used.contains(i)) {
            continue;
        }
        used.extend(g.ids.iter().copied());
        ranked.push(g);
    }
    ranked
}

fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let mut lines = input.lines().map(|v| {
        v.split_ascii_whitespace()
            .map(|s| s.parse::<i64>().unwrap())
            .collect::<Vec<_>>()
    });
    let dim: [i64; 2] = lines.next().unwrap().try_into().unwrap();
    assert!(dim.iter().all(|x| (1..=100000).contains(x)));
    let mut nodes = Vec::new();
    for a in lines {
        assert!(a.len() == 7 && nodes.len() < 384);
        let n = Node {
            idx: a[0],
            parent: a[1],
            tag: a[2],
            r: a[3..].try_into().unwrap(),
        };
        if (0..2).all(|k| n.at(k) >= 0 && n.len(k) > 0 && n.at(k) + n.len(k) <= dim[k]) {
            nodes.push(n);
        }
    }
    let gs = groups(&nodes, dim);
    let distinct = nodes.iter().map(|n| n.r).collect::<BTreeSet<_>>().len();
    println!("{} {} {}", nodes.len(), distinct, gs.len());
    for g in gs.into_iter().take(3) {
        println!(
            "{} {} {} {} {} {} {}",
            g.axis,
            g.ids.len(),
            g.min,
            g.max,
            g.span,
            g.score,
            g.ids[0]
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> Vec<Node> {
        (0..5)
            .map(|i| Node {
                idx: i,
                parent: 1,
                tag: 37,
                r: [i * 38, 3, 40, 22],
            })
            .collect()
    }
    #[test]
    fn aligned() {
        let a = groups(&row(), [200, 100]);
        assert_eq!((a.len(), a[0].axis, a[0].min, a[0].span), (1, 0, 40, 192));
    }
    #[test]
    fn opaque() {
        let mut b = row();
        for n in &mut b {
            n.tag = 802;
            n.parent = 55;
        }
        assert_eq!(groups(&b, [200, 100]), groups(&row(), [200, 100]));
    }
    #[test]
    fn vertical() {
        let mut b = row();
        for n in &mut b {
            n.r.swap(0, 1);
            n.r.swap(2, 3);
        }
        assert_eq!(groups(&b, [100, 200])[0].axis, 1);
    }
    #[test]
    fn separate() {
        let mut b = row();
        b[0].parent = 2;
        b[1].tag = 3;
        assert_eq!(groups(&b, [200, 100])[0].ids, vec![2, 3, 4]);
    }
    #[test]
    fn overlay() {
        let mut b = row();
        for n in &mut b {
            n.r[0] = 0;
        }
        assert!(groups(&b, [200, 100]).is_empty());
    }
    #[test]
    fn empty() {
        assert!(groups(&[], [200, 100]).is_empty());
    }
}
