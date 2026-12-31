//! A and B do not inspect a RuntimeId, a HWND, the application or expected content.
use crate::model::*;
type Links = Vec<Option<usize>>;

fn features(n: &Node, s: [i32; 2]) -> [i64; 4] {
    let r = n.pos;
    let (width, height) = (s[0] as i64, s[1] as i64);
    [
        (2 * r.x as i64 + r.w as i64) * 500 / width,
        (2 * r.y as i64 + r.h as i64) * 500 / height,
        r.w as i64 * 500 / width,
        r.h as i64 * 500 / height,
    ]
}
fn delta(a: [i64; 4], b: [i64; 4]) -> i64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).abs()).sum()
}
// A. Mutual nearest neighbours in normalized centre and size coordinates. Ties abstain.
pub fn geometry(a: &[Node], sa: [i32; 2], b: &[Node], sb: [i32; 2]) -> Links {
    fn best(a: &[Node], sa: [i32; 2], b: &[Node], sb: [i32; 2]) -> Links {
        let mut out = vec![None; a.len()];
        for (i, n) in a.iter().enumerate().skip(1) {
            if !n.framed(sa) {
                continue;
            }
            let mut min = 240;
            let f = features(n, sa);
            for (j, t) in b.iter().enumerate().skip(1) {
                if !t.framed(sb) {
                    continue;
                }
                let d = delta(f, features(t, sb));
                if d < min {
                    min = d;
                    out[i] = Some(j)
                } else if d == min {
                    out[i] = None
                }
            }
        }
        out
    }
    let mut ab = best(a, sa, b, sb);
    let ba = best(b, sb, a, sa);
    for (i, t) in ab.iter_mut().enumerate() {
        if t.is_some_and(|j| ba[j] != Some(i)) {
            *t = None;
        }
    }
    ab
}

// B. Align sibling sequences under matched parents. Equal generic roles are
// required. Geometry breaks ties; a change in visibility is not forbidden.
pub fn sequence(a: &[Node], sa: [i32; 2], b: &[Node], sb: [i32; 2]) -> Links {
    fn children(ns: &[Node]) -> Vec<Vec<usize>> {
        let mut c = vec![vec![]; ns.len()];
        for (i, n) in ns.iter().enumerate().skip(1) {
            c[n.parent].push(i)
        }
        c
    }
    let (ca, cb) = (children(a), children(b));
    let mut out = vec![None; a.len()];
    let mut pending = vec![(0, 0)];
    while let Some((i, j)) = pending.pop() {
        let (x, y) = (&ca[i], &cb[j]);
        let (n, m) = (x.len(), y.len());
        if n == 0 || m == 0 {
            continue;
        }
        let mut dp = vec![vec![0i64; m + 1]; n + 1];
        let mut take = vec![vec![false; m + 1]; n + 1];
        for u in 1..=n {
            for v in 1..=m {
                let p = x[u - 1];
                let q = y[v - 1];
                let (l, r) = (&a[p], &b[q]);
                let skip = dp[u - 1][v].max(dp[u][v - 1]);
                dp[u][v] = skip;
                if l.role <= 0 || l.role != r.role {
                    continue;
                }
                let d = if l.pos.valid() && r.pos.valid() {
                    delta(features(l, sa), features(r, sb)).min(280)
                } else {
                    170
                };
                let gain = 320 - d
                    + if ca[p].len() == cb[q].len() { 35 } else { 0 }
                    + if l.ctl == r.ctl { 25 } else { 0 };
                if dp[u - 1][v - 1] + gain > skip {
                    dp[u][v] = dp[u - 1][v - 1] + gain;
                    take[u][v] = true;
                }
            }
        }
        let (mut u, mut v) = (n, m);
        while u > 0 && v > 0 {
            if take[u][v] {
                let (p, q) = (x[u - 1], y[v - 1]);
                out[p] = Some(q);
                pending.push((p, q));
                u -= 1;
                v -= 1;
            } else if dp[u - 1][v] >= dp[u][v - 1] {
                u -= 1;
            } else {
                v -= 1;
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_middle() {
        let a = fake(&[9, 1, 2, 1]);
        let mut b = a.clone();
        b.remove(2);
        assert_eq!(
            sequence(&a, [200, 40], &b, [200, 40]),
            vec![None, Some(1), None, Some(2)]
        );
    }
    #[test]
    fn parent_change() {
        let mut a = fake(&[2, 1, 4]);
        a[2].parent = 1;
        let mut b = a.clone();
        b[1].role = 3;
        assert!(sequence(&a, [240, 90], &b, [240, 90])[2].is_none());
    }
    #[test]
    fn role_swap() {
        let a = fake(&[0, 1, 2]);
        let mut b = a.clone();
        b[1].role = 3;
        assert_eq!(geometry(&a, [180, 80], &b, [180, 80])[1], Some(1));
        assert_eq!(sequence(&a, [180, 80], &b, [180, 80])[1], None);
    }
    #[test]
    fn same_rect_collision() {
        let mut a = fake(&[0, 1, 1]);
        a[1].pos = a[2].pos;
        assert_eq!(geometry(&a, [180, 80], &a, [180, 80])[1], None);
        a[1].id = a[2].id.clone();
        assert!(unique(&a).is_empty());
    }
    #[test]
    fn no_use_of_id() {
        let a = fake(&[0, 1, 2]);
        let mut b = a.clone();
        for n in &mut b {
            n.id.clear();
            n.native = 123;
        }
        let s = [180, 80];
        assert_eq!(geometry(&a, s, &a, s), geometry(&a, s, &b, s));
        assert_eq!(sequence(&a, s, &a, s), sequence(&a, s, &b, s));
    }
}
