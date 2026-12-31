use crate::{
    choice::{Input, Size},
    desktop::State,
    job::Target,
    model::Tree,
    native,
    platform::*,
    worker::Worker,
    Result,
};
use std::{collections::HashMap, time::Instant};

#[derive(Default)]
pub struct Ids {
    map: HashMap<Vec<i32>, i32>,
    local: Option<(H, u32, i32)>,
}
fn ints(v: &[i32]) -> String {
    v.iter().map(i32::to_string).collect::<Vec<_>>().join(" ")
}
impl Ids {
    fn convert(&mut self, input: &mut Input, t: &Tree) {
        for n in &t.nodes {
            let tok = if n.id.is_empty() {
                0
            } else {
                let next = self.map.len() as i32 + 1;
                *self.map.entry(n.id.clone()).or_insert(next)
            };
            let r = n.pos;
            let row = [
                tok,
                n.parent as i32,
                n.role,
                r.x,
                r.y,
                r.w,
                r.h,
                n.off,
                n.enabled,
                n.ctl,
                n.exp,
                n.sel,
                n.toggle,
                n.focus,
                n.focusable,
                n.invoke,
                n.sc[0],
                n.sc[1],
                n.view[0],
                n.view[1],
                n.offset[0],
                n.offset[1],
                n.grid[0],
                n.grid[1],
                n.span[0],
                n.span[1],
                n.foreign as i32,
            ];
            input.items.push(row);
        }
    }
    pub fn capture(
        &mut self,
        t: &Target,
        w: &Worker,
        s: State,
        limit: Size,
        i: usize,
    ) -> Result<Input> {
        let start = Instant::now();
        let epoch = unsafe { GetTickCount64() };
        let light = native::rails(t, s, limit, i)?;
        let native = native::read(t, s, Some(i))?;
        let bars = native.scrollbar(t, s.dpi);
        let primary = start.elapsed().as_micros();
        let a = w.shot(t, s)?;
        let first = start.elapsed().as_micros();
        pause(95);
        let b = w.shot(t, s)?;
        let stable = a.consistent(&b);
        // Exact ordered structure at the same size. A matching slot by itself
        // cannot supply an identity across a change in viewport.
        let mut slots = Vec::new();
        for (ix, n) in a.nodes.iter().enumerate() {
            let anchored = ix == 0 || (n.parent < ix && slots[n.parent] == 1);
            let repeated = b
                .nodes
                .get(ix)
                .is_some_and(|m| n.parent == m.parent && n.equivalent(m));
            slots.push(i32::from(anchored && repeated));
        }
        println!("LAB SLOTS {i} {}", ints(&slots));
        let key = (native.h, native.tid, native.kind);
        let same = *self.local.get_or_insert(key) == key && native == native::read(t, s, None)?;
        let mut input = Input {
            size: s.size(),
            rail: light[0] - s.size()[0],
            limit,
            incomplete: stable.cut || stable.skips > 0,
            ..Default::default()
        };
        self.convert(&mut input, &stable);
        input.local = vec![
            native.kind,
            same as i32,
            native.size[0],
            native.size[1],
            native.n,
            native.capacity,
            native.page[0],
            native.page[1],
            native.range[0],
            native.range[1],
            native.pitch,
            native.header,
            native.scrolled as i32,
        ];
        input.local.extend(bars);
        input.local.extend(native.columns);
        let all = start.elapsed().as_micros();
        println!("LAB CLOCK {i} {epoch} {}", unsafe { GetTickCount64() });
        println!(
            "LAB COST {i} {primary} {first} {all} {} {} {} {} {} {} {}",
            a.us,
            b.us,
            a.nodes.len(),
            b.nodes.len(),
            stable.index().len(),
            stable.skips,
            stable.cut as u8
        );
        println!(
            "LAB OBS {i} {} {} {} {} {} {}",
            input.size[0],
            input.size[1],
            limit[0],
            limit[1],
            input.incomplete as u8,
            input.items.len()
        );
        println!("LAB LOCAL {i} {}", ints(&input.local));
        for (j, row) in input.items.iter().enumerate() {
            println!("LAB ITEM {i} {j} {}", ints(row));
        }
        ok(t.state()? == s, "observed-change")?;
        Ok(input)
    }
}
