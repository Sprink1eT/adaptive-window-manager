//! Only fixed numeric observations and session-local ordinals leave the VM.
//! The host compares optional reference labels AFTER exit. Geometry for that join
//! lives only in the restricted per-job scratch directory.
use crate::{impact::*, model::*, regions::*, scoring::*, units::*};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

fn audit_id(p: &Pair, h: usize) -> usize {
    p.trees[0]
        .audit
        .iter()
        .position(|m| m.handle == h)
        .map_or(0, |n| n + 1)
}
fn audit(base: &Pair, p: &Pair, phase: usize) {
    for m in &p.trees[0].audit {
        let id = audit_id(base, m.handle);
        let both = p.trees[1].audit.contains(m)
            && p.children[0].get(&m.handle) == p.children[1].get(&m.handle);
        let linked = id > 0
            && base.trees[0].audit[id - 1].kind == m.kind
            && base.children[0]
                .get(&m.handle)
                .zip(p.children[0].get(&m.handle))
                .is_some_and(|(a, b)| a.tid == b.tid);
        println!(
            "LAB NATIVE {phase} {} {} {} {} {} {} {} {} {} {}",
            if linked { id } else { 0 },
            both as u8,
            m.kind,
            m.count,
            m.top,
            m.page,
            m.v,
            m.h,
            m.w,
            m.ht
        );
    }
}
fn raw(first: &Scan, scan: &Scan, phase: usize) {
    let mut status = [0usize; 8];
    let (mut compressed, mut inner, mut ornaments) = (0, 0, 0);
    let a = &first.p.trees[0].nodes;
    for &i in first.strong.values() {
        let n = &a[i];
        if !n.framed(first.p.size) {
            continue;
        }
        let obs = scan.cell(first.p, i, None, 0);
        status[obs.state as usize] += 1;
        if obs.state == FULL && obs.has(WIDTH | HEIGHT) {
            compressed += 1;
        }
        if obs.state == GONE {
            if lineage(a, i).skip(1).any(|j| family(a, j).is_some()) {
                inner += 1
            }
            if matches!(n.role, 50006 | 50020 | 50038) {
                ornaments += 1
            }
        }
    }
    print!(
        "LAB LOSS {phase} {} {compressed} {inner} {ornaments}",
        area_loss(first.p.size, scan.p.size)
    );
    for s in status {
        print!(" {s}");
    }
    println!();
}
fn relation(phase: usize, base: &Pair, units: &[Unit], parts: &[Partition; 4], q: &Pair) {
    let current = inventory(q);
    let ns = &q.trees[0].nodes;
    let after = partitions(ns, &current, &Vec::new());
    let initial = &base.trees[0].nodes;
    let id = |n: &Node| (n.role, n.id.clone());
    let refs = units
        .iter()
        .enumerate()
        .map(|(k, u)| (id(&initial[u.i]), k))
        .collect::<HashMap<_, _>>();
    let mut common = vec![];
    let mut fresh = BTreeMap::<Kind, (usize, usize)>::new();
    for (j, v) in current.iter().enumerate() {
        if let Some(&i) = refs
            .get(&id(&ns[v.i]))
            .filter(|&&i| units[i].kind == v.kind)
        {
            common.push((i, j));
        } else {
            let p = fresh.entry(v.kind).or_default();
            p.0 += 1;
            p.1 += (ns[v.i].enabled == 1) as usize;
        }
    }
    // The calibrated reference is checked against a NEW cold partition. This is
    // intentionally agreement, not a ground-truth test of the motion model.
    print!("LAB LINK {phase} {} {}", current.len(), common.len());
    for (p, q) in parts.iter().zip(&after) {
        for c in consistency(p, q, &common) {
            print!(" {c}");
        }
    }
    println!();
    for (kind, (n, on)) in fresh {
        println!("LAB NEW {phase} {} {n} {on}", kind as i32);
    }
}
pub fn report(points: &[Pair]) {
    let scans = points.iter().map(Scan::new).collect::<Vec<_>>();
    let base = &points[0];
    let ns = &base.trees[0].nodes;
    let units = inventory(base);
    let parts = partitions(ns, &units, &history(points, &units));
    let refs = reference(&units, ns, &parts[3]);
    let mut cells = vec![];
    let mut local = String::new();
    for (k, u) in units.iter().enumerate() {
        let n = &ns[u.i];
        let r = n.pos;
        writeln!(local, "{} {} {} {} {} {}", k, n.role, r.x, r.y, r.w, r.h).unwrap();
        println!(
            "LAB UNIT {k} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            u.kind as i32,
            n.role,
            u.i,
            u.owner,
            ns[u.owner].role,
            u.explicit as u8,
            u.fold,
            parts[0][k],
            parts[1][k],
            parts[2][k],
            parts[3][k],
            refs[k],
            audit_id(base, self_or_owner(ns, *u))
        );
        let path = scans
            .iter()
            .map(|s| s.cell(base, u.i, Some(u), refs[k]))
            .collect::<Vec<_>>();
        let mut line = format!("LAB TRACE {k}");
        for c in &path {
            write!(line, " {},{},{},{}", c.state, c.w, c.h, c.flags).unwrap();
        }
        println!("{line}");
        cells.push(path);
    }
    // Never open an existing file, including one supplied by a child process.
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open("units.dat")
    {
        let _ = std::io::Write::write_all(&mut f, local.as_bytes());
    }
    for (phase, s) in scans.iter().enumerate() {
        let p = s.p;
        let [a, b] = &p.trees;
        let possible = a
            .nodes
            .iter()
            .enumerate()
            .filter(|&(i, n)| n.framed(p.size) && family(&a.nodes, i).is_some())
            .count();
        println!(
            "LAB READ {phase} {} {} {} {} {} {} {} {} {} {} {} {}",
            a.nodes.len(),
            b.nodes.len(),
            a.ms,
            b.ms,
            a.skips,
            b.skips,
            a.cut as u8,
            b.cut as u8,
            s.strong.len(),
            possible,
            p.children[0].len(),
            p.children[1].len()
        );
        audit(base, p, phase);
        raw(&scans[0], s, phase);
        relation(phase, base, &units, &parts, p);
    }
    tasks(&units, &parts[3], &cells, points.len());
}
