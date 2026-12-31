//! Competing costs. None infer a task or a personal preference.
//! We explicitly keep raw loss, window area, and retained task capacity separate.
use crate::{impact::*, model::*, regions::*, units::*};

pub fn area_loss(base: [i32; 2], now: [i32; 2]) -> i64 {
    let a = base[0] as i64 * base[1] as i64;
    if a <= 0 {
        return -1;
    }
    ((a - now[0] as i64 * now[1] as i64) * 10000 / a).max(0)
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Capacity {
    pub total: usize,
    pub full: usize,
    pub unresolved: usize,
    pub smaller: usize,
    pub enabled: usize,
    pub confirmed: usize,
    pub direct_lost: usize,
    pub folded: usize,
    pub protected_lost: usize,
}
impl Capacity {
    pub fn observe(&mut self, base: Cell, current: Cell) {
        self.total += 1;
        let now = current.state == FULL;
        self.full += now as usize;
        self.unresolved += matches!(current.state, UNKNOWN | GONE | REBOUND) as usize;
        self.smaller += (now && current.has(WIDTH | HEIGHT)) as usize;
        self.enabled += (now && current.has(ENABLED)) as usize;
        self.confirmed += (now && current.has(ENABLED) && current.has(HIT)) as usize;
        self.direct_lost +=
            (base.state == FULL && base.has(ENABLED) && (!now || !current.has(ENABLED))) as usize;
        self.folded += current.has(CLOSED) as usize;
        // A flag to inspect, NOT evidence of the user's intent.
        self.protected_lost +=
            (base.state == FULL && base.has(FOCUSED | SELECTED) && !now) as usize;
    }
    // 1 satisfies a declared direct-in-frame constraint, -1 violates it,
    // 0 unresolved. A different route to an equivalent task is never inferred.
    pub fn gate(&self, floor: usize) -> i32 {
        if self.full >= floor {
            1
        } else if self.full + self.unresolved < floor {
            -1
        } else {
            0
        }
    }
}
pub fn reference(u: &[Unit], ns: &[Node], parts: &Partition) -> Vec<i32> {
    let mut out = vec![0; u.len()];
    for indices in groups(parts).values() {
        let rows: Vec<_> = indices
            .iter()
            .copied()
            .filter(|&k| u[k].kind == Kind::Row)
            .collect();
        let h = row_reference(&rows.iter().map(|&k| ns[u[k].i].pos.h).collect::<Vec<_>>());
        for k in rows {
            out[k] = h.max(ns[u[k].i].pos.h);
        }
    }
    out
}
pub fn tasks(units: &[Unit], p: &Partition, cells: &[Vec<Cell>], phases: usize) {
    for (zone, indices) in groups(p) {
        let rows = indices.iter().any(|&k| units[k].kind == Kind::Row);
        let columns = indices.iter().any(|&k| units[k].kind == Kind::Column);
        let mut kinds = indices.iter().map(|&k| units[k].kind).collect::<Vec<_>>();
        kinds.sort_unstable();
        kinds.dedup();
        for kind in kinds {
            let mut line = format!("LAB CAP {zone} {}", kind as i32);
            for phase in 0..phases {
                let mut c = Capacity::default();
                for &k in &indices {
                    if units[k].kind == kind {
                        c.observe(cells[k][0], cells[k][phase]);
                    }
                }
                let gate = match kind {
                    Kind::Row if rows && columns => c.gate(8),
                    Kind::Column if rows && columns => c.gate(4),
                    _ => 2,
                };
                line.push_str(&format!(
                    " {},{},{},{},{},{},{},{},{},{}",
                    c.total,
                    c.full,
                    c.unresolved,
                    c.smaller,
                    c.enabled,
                    c.confirmed,
                    c.direct_lost,
                    c.folded,
                    c.protected_lost,
                    gate
                ));
            }
            println!("{line}");
        }
    }
}
