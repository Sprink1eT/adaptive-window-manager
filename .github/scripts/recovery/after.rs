//! Falsification after a real, authorized size change. This cannot authorize
//! the change, establish semantic identity or prove a user's task is intact.
use crate::choice::{action, valid, Candidate, Input, Item, P, R, TOK};
fn ancestors(a: &Input, i: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(Some(i), |&j| {
        let p = a.items[j][P] as usize;
        (p < j).then_some(p)
    })
    .skip(1)
}
fn counted(a: &Input, i: usize) -> bool {
    let n = &a.items[i];
    (action(n) || matches!(n[R], 50008 | 50021 | 50023 | 50028 | 50030 | 50036))
        && !ancestors(a, i).any(|j| matches!(a.items[j][R], 50014 | 50037))
}
fn within(n: &Item, clip: [i32; 4]) -> bool {
    n[3] >= clip[0]
        && n[4] >= clip[1]
        && n[3] + n[5] <= clip[0] + clip[2]
        && n[4] + n[6] <= clip[1] + clip[3]
}
fn visible(a: &Input, i: usize) -> bool {
    let n = &a.items[i];
    valid(n)
        && n[7] == 0
        && within(n, [0, 0, a.size[0], a.size[1]])
        && ancestors(a, i).all(|j| {
            let v = &a.items[j];
            let bounds = v[16] == 1
                || v[17] == 1
                || matches!(v[R], 50008 | 50021 | 50023 | 50028 | 50030 | 50036);
            !bounds || (valid(v) && v[7] == 0 && within(n, [v[3], v[4], v[5], v[6]]))
        })
}
fn lookup(a: &Input, id: i32) -> Option<usize> {
    if id <= 0 {
        return None;
    }
    let mut ids = a.items.iter().enumerate().filter(|(_, n)| n[TOK] == id);
    let (i, _) = ids.next()?;
    ids.next().is_none().then_some(i)
}
fn local(c: Candidate, before: &Input, now: &Input) -> Option<bool> {
    let a = &before.local;
    let b = &now.local;
    if a.len() < 18
        || b.len() != a.len()
        || a[0] != b[0]
        || a[1] != 1
        || b[1] != 1
        || a[4] != b[4]
        || a[12] != 0
        || b[12] != 0
        || a[18..] != b[18..]
    {
        return None;
    }
    if b[7] < a[7] || b[6] < a[6] {
        return Some(false);
    }
    if c.size[1] > before.size[1] && b[7] < a[4] {
        return Some(false);
    }
    if c.size[0] > before.size[0] {
        if a[0] == 1 {
            if c.target <= 0 || c.target as usize > a.len() - 18 {
                return None;
            }
            return Some(b[2] >= a[18..18 + c.target as usize].iter().sum());
        }
        if a[0] != 2 || a[8] <= 0 || a[8] != b[8] {
            return None;
        }
        return Some(b[6] >= a[8]);
    }
    Some(true)
}
fn check(c: Candidate, a: &Input, b: &Input) -> Option<bool> {
    if c.route == 0 || b.size != c.size {
        return None;
    }
    match c.route {
        1 => local(c, a, b),
        2 => {
            let p = lookup(b, c.witness)?;
            let j = lookup(b, c.target)?;
            let original = &a.items[lookup(a, c.target)?];
            Some(
                ancestors(b, j).any(|ix| ix == p)
                    && b.items[j][R] == original[R]
                    && visible(b, j)
                    && action(&b.items[j]),
            )
        }
        3 => {
            let n = &b.items[lookup(b, c.witness)?];
            Some(n[16] == 0 && n[18] == 100_000 && n[7] == 0)
        }
        4 => {
            let [need, w, active, _, _] = b.flow;
            (a.fast && b.fast && need > 0 && a.flow[0] == need).then_some(active == 0 && w >= need)
        }
        _ => None,
    }
}
// Local goal -1 unknown, 0 refuted, 1 observed. Old stable, lost, unpaired,
// unstable, full 3-point matches, disagreements, missing point evidence,
// and candidate-target hit / mixed / unknown. Never count unknown as success.
pub fn assess(c: Candidate, a: &Input, b: &Input) -> [i32; 9] {
    let mut v = [0; 9];
    v[0] = check(c, a, b).map_or(-1, i32::from);
    v[8] = -1;
    for (i, n) in a.items.iter().enumerate() {
        if !counted(a, i) {
            continue;
        }
        if n[TOK] <= 0 && n[7] == 0 {
            v[4] += 1;
            continue;
        }
        if !visible(a, i) {
            continue;
        }
        v[1] += 1;
        let Some(j) = lookup(b, n[TOK]) else {
            v[3] += 1;
            continue;
        };
        if !visible(b, j) || n[R] != b.items[j][R] || !counted(b, j) {
            v[2] += 1
        }
    }
    for (i, n) in b.items.iter().enumerate() {
        if n[R] != 50000 || !counted(b, i) || !visible(b, i) {
            continue;
        }
        let score = match b.points.iter().find(|x| x[0] == n[TOK]) {
            Some(&[_, 7, 7]) => {
                v[5] += 1;
                1
            }
            Some(&[_, valid, matched]) if valid != matched => {
                v[6] += 1;
                0
            }
            _ => {
                v[7] += 1;
                -1
            }
        };
        if c.route == 2 && n[TOK] == c.target {
            v[8] = score
        }
    }
    v
}
