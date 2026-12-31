//! Optional, post-move only. Never move the pointer or send an input event.
//! This may refute an exposed rectangle. No finite set of hits proves visibility.
use super::{Com, Reader, P};
use crate::{job::Target, model::Tree, platform::*, Result};
use std::{collections::HashMap, mem, ptr, time::Instant};
#[link(name = "user32")]
extern "system" {
    fn WindowFromPoint(pt: u64) -> H;
}
impl Reader {
    pub(super) unsafe fn sample(
        &self,
        t: &Target,
        origin: [i32; 2],
        tree: &Tree,
        guard: &impl Fn() -> Result<()>,
        owned: &impl Fn(u32) -> bool,
    ) -> Result<HashMap<Vec<i32>, [u8; 2]>> {
        let mut out = HashMap::new();
        if tree.cut || GetForegroundWindow() != t.h {
            return Ok(out);
        }
        let view = t.state()?;
        ok(view.frame[..2] == origin, "point-frame")?;
        let ids = tree.index();
        let get: unsafe extern "system" fn(P, u64, P, *mut P) -> i32 =
            mem::transmute(self.automation.slot(11));
        let start = Instant::now();
        let mut budget = 72;
        for (i, n) in tree.nodes.iter().enumerate() {
            let r = n.pos;
            if n.role != 50000
                || n.off != 0
                || !r.fits(view.size())
                || r.w < 8
                || r.h < 8
                || ids.get(n.id.as_slice()) != Some(&i)
            {
                continue;
            }
            let mut pair = [0u8; 2];
            for (k, col) in [2, r.w / 2, r.w - 3].into_iter().enumerate() {
                if budget == 0 || start.elapsed().as_millis() >= 1100 {
                    break;
                }
                let x = origin[0] + r.x + col;
                let y = origin[1] + r.y + r.h / 2;
                let pt = (x as u32 as u64) | ((y as u32 as u64) << 32);
                let valid = || {
                    let hit = WindowFromPoint(pt);
                    hit != 0 && GetAncestor(hit, 2) == t.h && owned(owner(hit).0)
                };
                guard()?;
                if !valid() {
                    continue;
                }
                let mut raw = ptr::null_mut();
                budget -= 1;
                if get(self.automation.0, pt, self.one.0, &mut raw) < 0 || raw.is_null() {
                    continue;
                }
                let p = Com(raw);
                guard()?;
                let pid = p.number(30002);
                if !valid() || !owned(pid as u32) {
                    continue;
                }
                ok(p.number(30019) != 1, "protected-control")?;
                let mut key = p.runtime();
                if key.is_empty() {
                    continue;
                }
                key.push(pid);
                let Some(&idx) = ids.get(key.as_slice()) else {
                    continue;
                };
                pair[0] |= 1 << k;
                let contains = std::iter::successors(Some(idx), |&j| {
                    (j > 0).then(|| tree.nodes[j].parent).filter(|&p| p < j)
                })
                .any(|j| j == i);
                if contains {
                    pair[1] |= 1 << k
                }
            }
            out.insert(n.id.clone(), pair);
        }
        ok(t.state()? == view, "point-change")?;
        Ok(out)
    }
}
