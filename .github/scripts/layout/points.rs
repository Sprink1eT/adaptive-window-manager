//! Sample the accessible hit target. Never move the pointer, click, or focus.
//! This diagnostic is separate from primary reads and all cold predictions.
use super::{Com, Reader, P};
use crate::{model::Tree, platform::*, Result};
use std::{collections::HashMap, mem, ptr, time::Instant};
#[link(name = "user32")]
extern "system" {
    fn WindowFromPoint(point: u64) -> H;
}
impl Reader {
    pub(super) unsafe fn sample(
        &self,
        h: H,
        pid: u32,
        origin: [i32; 2],
        t: &Tree,
        guard: &impl Fn() -> Result<()>,
    ) -> Result<HashMap<usize, [u8; 2]>> {
        let mut masks = HashMap::new();
        if t.cut {
            return Ok(masks);
        }
        let ids = t.index();
        let get: unsafe extern "system" fn(P, u64, P, *mut P) -> i32 =
            mem::transmute(self.automation.slot(11));
        let mut frame = [0; 4];
        ok(
            DwmGetWindowAttribute(h, 9, frame.as_mut_ptr(), 16) >= 0 && frame[..2] == origin,
            "hit-frame",
        )?;
        let mut probes = 0;
        let start = Instant::now();
        for (i, n) in t.nodes.iter().enumerate() {
            let r = n.pos;
            if n.role != 50000
                || !r.valid()
                || r.w < 9
                || r.h < 8
                || ids.get(n.id.as_slice()) != Some(&i)
            {
                continue;
            }
            let mut pair = [0u8; 2];
            for (k, u) in [3, r.w / 2, r.w - 4].into_iter().enumerate() {
                if probes >= 150 || start.elapsed().as_millis() >= 1350 {
                    break;
                }
                let (x, y) = (origin[0] + r.x + u, origin[1] + r.y + r.h / 2);
                if x < frame[0] || y < frame[1] || x >= frame[2] || y >= frame[3] {
                    continue;
                }
                let pt = (x as u32 as u64) | ((y as u32 as u64) << 32);
                guard()?;
                let valid = || {
                    let hit = WindowFromPoint(pt);
                    hit != 0 && GetAncestor(hit, 2) == h && owner(hit).0 == pid
                };
                if !valid() {
                    continue;
                }
                let mut out = ptr::null_mut();
                probes += 1;
                let hr = get(self.automation.0, pt, self.one.0, &mut out);
                if hr < 0 || out.is_null() {
                    continue;
                }
                let peer = Com(out);
                guard()?;
                if !valid() || peer.number(30002) as u32 != pid {
                    continue;
                }
                ok(peer.number(30019) != 1, "protected-control")?;
                let hit = peer.runtime();
                let Some(&j) = ids.get(hit.as_slice()) else {
                    continue;
                };
                pair[0] |= 1 << k;
                if t.lineage(j).any(|z| z == i) {
                    pair[1] |= 1 << k
                }
            }
            masks.insert(i, pair);
        }
        Ok(masks)
    }
}
