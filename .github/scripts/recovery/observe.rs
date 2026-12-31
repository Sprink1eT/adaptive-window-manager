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
    rail: Option<native::Source>,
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
        w: &Option<Worker>,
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
        let read = |points| match w {
            Some(worker) => worker.shot(t, s, points),
            None => Ok(Tree {
                cut: true,
                ..Tree::default()
            }),
        };
        let mut a = read(false)?;
        let first = start.elapsed().as_micros();
        if w.is_some() {
            pause(95)
        }
        let mut b = read(i == 2)?;
        let compatible = |p: &Tree, q: &Tree| {
            p.nodes.len() == q.nodes.len()
                && p.nodes
                    .iter()
                    .zip(q.nodes.iter())
                    .all(|(n, m)| n.parent == m.parent && n.equivalent(m))
        };
        if i == 0 && w.is_some() && !compatible(&a, &b) {
            let start_retry = Instant::now();
            let counts = [a.nodes.len(), b.nodes.len()];
            pause(95);
            a = b;
            b = read(false)?;
            println!(
                "LAB REVISIT {} {} {} {} {}",
                counts[0],
                counts[1],
                b.nodes.len(),
                u8::from(compatible(&a, &b)),
                start_retry.elapsed().as_micros()
            );
        }
        let quick = w.is_none();
        let mut check = [-1; 5];
        if quick {
            let second = native::rails(t, s, limit, i + 100)?;
            ok(light == second, "moving-rail")?;
            if i == 0 {
                self.rail = light
            }
            if let Some(source) = self.rail {
                check = source.witness(t, s)?;
                if i == 1 {
                    ok(self.rail == light, "stale-rail")?
                }
            }
            println!("LAB FAST {i} {}", ints(&check));
        }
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
            rail: light.map_or(0, |z| z.gap),
            fast: quick,
            flow: check,
            limit,
            incomplete: stable.cut || stable.skips > 0 || !compatible(&a, &b),
            ..Default::default()
        };
        self.convert(&mut input, &stable);
        for (n, item) in stable.nodes.iter().zip(input.items.iter()) {
            if let Some(&[samples, matched]) = b.points.get(&n.id) {
                println!("LAB POINT {i} {} {samples} {matched}", item[0]);
                input.points.push([item[0], samples.into(), matched.into()]);
            }
        }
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
