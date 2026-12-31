//! Semantics of anonymous UIA nodes. This is the common unit inventory for all partitions.
//! A control embedded in another control can be a sub-action. Images, text, chrome,
//! scroll bars, container and content copies do not create additional actions.
use crate::model::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum Kind {
    Command = 1,
    Menu,
    Tab,
    Row,
    Column,
    Editor,
    Document,
    Disclosure,
    Choice,
    Auxiliary,
    Range,
}
use Kind::*;
pub fn lineage(ns: &[Node], start: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(Some(start), move |&i| {
        (i > 0).then(|| ns[i].parent).filter(|&p| p < i)
    })
}
pub fn disclosure(n: &Node) -> bool {
    matches!(n.role, 50025 | 50026 | 50033) && matches!(n.exp, 0..=2)
}
pub fn family(ns: &[Node], i: usize) -> Option<Kind> {
    let n = &ns[i];
    let below = |roles: &[i32]| lineage(ns, i).skip(1).any(|j| roles.contains(&ns[j].role));
    if i == 0 || below(&[50037, 50014, 50012, 50022]) {
        return None;
    }
    // A disclosure header's toggle is not a second disclosure.
    if n.role == 50002
        && disclosure(&ns[n.parent])
        && n.exp < 0
        && n.pos.h > 0
        && n.pos.w >= ns[n.parent].pos.w - 2
    {
        return None;
    }
    if disclosure(n) {
        return Some(Disclosure);
    }
    let host = below(&[50019, 50007, 50024, 50029, 50035, 50003, 50031]);
    Some(match n.role {
        50000 | 50005 | 50031 if host => Auxiliary,
        50000 | 50005 | 50031 => Command,
        50002 | 50003 | 50013 => Choice,
        50004 if !host && !below(&[50004, 50030]) => Editor,
        50007 | 50024 | 50029 if !below(&[50003]) => Row,
        50011 => Menu,
        50015 | 50016 => Range,
        50019 => Tab,
        50030 if !below(&[50004, 50030]) => Document,
        50035 => Column,
        _ => return None,
    })
}
pub fn domain(kind: Kind) -> Kind {
    match kind {
        Column => Row,
        Choice | Range => Command,
        _ => kind,
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Unit {
    pub i: usize,
    pub kind: Kind,
    pub owner: usize,
    pub explicit: bool,
    pub fold: usize,
}
pub fn unit(ns: &[Node], i: usize) -> Option<Unit> {
    let kind = family(ns, i)?;
    let mut up = lineage(ns, i).skip(1);
    let fold = lineage(ns, i)
        .skip(1)
        .find(|&j| disclosure(&ns[j]))
        .unwrap_or(0);
    let scope = up.find(|&j| {
        let a = ns[j].role;
        match kind {
            Row | Column => matches!(a, 50008 | 50023 | 50028 | 50036),
            Tab => a == 50018,
            Menu => matches!(a, 50009 | 50010),
            Auxiliary => matches!(a, 50019 | 50007 | 50024 | 50029 | 50035 | 50003 | 50031),
            _ => matches!(a, 50021 | 50026 | 50040 | 50009 | 50010 | 50017) || disclosure(&ns[j]),
        }
    });
    Some(Unit {
        i,
        kind,
        owner: scope.unwrap_or(ns[i].parent),
        explicit: scope.is_some(),
        fold,
    })
}
pub fn inventory(pair: &Pair) -> Vec<Unit> {
    let ns = &pair.trees[0].nodes;
    let stable = strong(pair);
    (1..ns.len())
        .filter(|&i| ns[i].framed(pair.size) && stable.get(ns[i].id.as_slice()) == Some(&i))
        .filter_map(|i| unit(ns, i))
        .collect()
}
pub fn self_or_owner(ns: &[Node], u: Unit) -> usize {
    lineage(ns, u.i)
        .find_map(|j| (ns[j].native != 0).then_some(ns[j].native))
        .unwrap_or(0)
}
