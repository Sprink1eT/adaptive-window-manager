//! Pure single-observation policy. It has no handles, app identifier, launch
//! settings, content, history, feedback, training data or access to later samples.
pub type Size = [i32; 2];
// An item is a numeric row. Token is a run-local ordinal, zero means unstable.
// token parent role x y w h off enabled ctl expand select toggle focus keyboard
// invoke scroll-x scroll-y view-x view-y offset-x offset-y grid-n grid-m pos total embedded
pub type Item = [i32; 27];
pub const TOK: usize = 0;
pub const P: usize = 1;
pub const R: usize = 2;
const X: usize = 3;
const Y: usize = 4;
const W: usize = 5;
const H: usize = 6;
const OFF: usize = 7;
const ENABLED: usize = 8;
const INVOKE: usize = 15;
const SX: usize = 16;
const VIEW: usize = 18;
const OFFSET: usize = 20;
// kind stable client-w client-h total page-rows px py rx ry pitch header
// scrolled horizontal vertical bar-w bar-h indent then each column width
#[derive(Default)]
pub struct Input {
    pub size: Size,
    pub limit: Size,
    pub incomplete: bool,
    pub items: Vec<Item>,
    pub local: Vec<i32>,
    pub rail: i32,
    pub fast: bool,
    pub points: Vec<[i32; 3]>,
    pub flow: [i32; 5],
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Candidate {
    pub route: i32,
    pub size: Size,
    pub witness: i32,
    pub target: i32,
}
pub fn valid(z: &Item) -> bool {
    z[TOK] > 0 && z[W] > 0 && z[H] > 0 && z[X..=H].iter().all(|n| n.unsigned_abs() <= 65535)
}
pub fn action(n: &Item) -> bool {
    n[ENABLED] == 1
        && (matches!(
            n[R],
            50000 | 50002 | 50003 | 50004 | 50011 | 50013 | 50019 | 50031
        ) || (n[INVOKE] == 1 && matches!(n[R], 50005 | 50007 | 50024 | 50029)))
}
fn inside(n: &Item, v: &Item) -> bool {
    n[X] >= v[X] && n[Y] >= v[Y] && n[X] + n[W] <= v[X] + v[W] && n[Y] + n[H] <= v[Y] + v[H]
}
fn fits(n: &Item, [w, h]: Size) -> bool {
    n[X] >= 0 && n[Y] >= 0 && n[X] + n[W] <= w && n[Y] + n[H] <= h
}
impl Input {
    fn keep(&self) -> Candidate {
        Candidate {
            size: self.size,
            ..Default::default()
        }
    }
    fn proposal(&self, route: i32, gap: Size, witness: i32, target: i32) -> Candidate {
        let mut size = self.size;
        for i in 0..2 {
            if gap[i] > 0 && gap[i] <= self.limit[i] - size[i] {
                size[i] += gap[i]
            }
        }
        if size == self.size {
            return self.keep();
        }
        Candidate {
            route,
            size,
            witness,
            target,
        }
    }
    fn pitch(&self) -> Option<i32> {
        let rows: Vec<_> = self
            .items
            .iter()
            .filter(|z| {
                valid(z) && z[OFF] == 0 && matches!(z[R], 50007 | 50029) && fits(z, self.size)
            })
            .collect();
        if rows.len() < 3 {
            return None;
        }
        let step = rows[0][H];
        if !(2..=512).contains(&step) {
            return None;
        }
        let mut ys: Vec<_> = rows.iter().map(|z| z[Y]).collect();
        ys.sort_unstable();
        (rows.iter().all(|z| z[P] == rows[0][P] && z[H] == step)
            && ys.windows(2).all(|v| v[1] - v[0] == step))
        .then_some(step)
    }
    fn native(&self) -> Candidate {
        let &[kind, stable, w, h, n, cap, px, py, rx, _ry, pitch, head, scrolled, _hs, _vs, _bw, _bh, _indent, ref columns @ ..] =
            self.local.as_slice()
        else {
            return self.keep();
        };
        if stable != 1
            || scrolled != 0
            || !matches!(kind, 1 | 2)
            || !(1..=1_000_000).contains(&n)
            || !(1..=8192).contains(&w)
            || !(1..=8192).contains(&h)
        {
            return self.keep();
        }
        let mut dx = 0;
        let mut target = 0;
        if kind == 1 && !columns.is_empty() && columns.iter().all(|v| (1..=65535).contains(v)) {
            let mut total = 0;
            for (i, v) in columns.iter().enumerate() {
                total += v;
                let d = total - w;
                if d > 0 && d <= self.limit[0] - self.size[0] {
                    dx = d;
                    target = 1 + i as i32;
                }
            }
        }
        if kind == 2 && px > 0 && px <= w && rx > px && rx - px <= self.limit[0] - self.size[0] {
            dx = rx - px;
        }
        let (step, top) = if kind == 2 {
            (pitch, 0)
        } else {
            (self.pitch().unwrap_or(-1), head)
        };
        let dy = if (2..=512).contains(&step)
            && top >= 0
            && top < h
            && py > 0
            && py < n
            && (h - top) / step == py
            && (kind != 1 || py == cap)
        {
            n * step - (h - top)
        } else {
            0
        };
        self.proposal(1, [dx, dy], kind, target)
    }
    fn clip(&self, i: usize) -> Option<usize> {
        let mut pos = i;
        for _ in 0..48 {
            let k = self.items[pos][P] as usize;
            if k >= pos {
                return None;
            }
            let z = &self.items[k];
            if z[R] == 50037 {
                return None;
            }
            if matches!(z[R], 50030 | 50021 | 50036 | 50028 | 50008) || z[SX] == 1 {
                return (valid(z) && z[OFF] == 0 && fits(z, self.size)).then_some(k);
            }
            pos = k;
        }
        None
    }
    // Look for a concrete action to the right of a visible peer. Absence of a
    // horizontal scroll bar does not exclude an overflow-clipped control.
    fn edge(&self) -> Candidate {
        let mut best = self.keep();
        if self.incomplete {
            return best;
        }
        let owners: Vec<_> = (0..self.items.len()).map(|i| self.clip(i)).collect();
        for (i, n) in self.items.iter().enumerate() {
            if !valid(n) || !action(n) {
                continue;
            }
            let Some(k) = owners[i] else { continue };
            let v = &self.items[k];
            if v[OFFSET] > 0 || n[X] < v[X] || n[Y] < v[Y] || n[Y] + n[H] > v[Y] + v[H] {
                continue;
            }
            let gap = n[X] + n[W] - (v[X] + v[W]);
            if gap <= 0 || gap > self.limit[0] - self.size[0] {
                continue;
            }
            let aligned = self.items.iter().enumerate().any(|(j, m)| {
                owners[j] == Some(k)
                    && valid(m)
                    && action(m)
                    && m[OFF] == 0
                    && inside(m, v)
                    && m[X] + m[W] <= n[X]
                    && m[Y] < n[Y] + n[H]
                    && n[Y] < m[Y] + m[H]
            });
            if aligned && self.size[0] + gap > best.size[0] {
                best = self.proposal(2, [gap, 0], v[TOK], n[TOK]);
            }
        }
        best
    }
    fn ratio(&self) -> Candidate {
        let mut best = self.keep();
        if self.incomplete {
            return best;
        }
        for n in &self.items {
            if !valid(n)
                || n[OFF] != 0
                || n[SX] != 1
                || n[OFFSET] != 0
                || !fits(n, self.size)
                || !(1..100_000).contains(&n[VIEW])
            {
                continue;
            }
            let view = i64::from(n[VIEW]);
            let extent = (100_000 * i64::from(n[W]) + view - 1) / view;
            let gap = extent - i64::from(n[W]);
            if gap > 0
                && gap <= i64::from(self.limit[0] - self.size[0])
                && gap > i64::from(best.size[0] - self.size[0])
            {
                best = self.proposal(3, [gap as i32, 0], n[TOK], 0)
            }
        }
        best
    }
    pub fn plan(&self) -> [Candidate; 4] {
        let paths = [self.native(), self.edge(), self.ratio()];
        let choice = paths
            .iter()
            .copied()
            .find(|c| c.route > 0)
            .unwrap_or_else(|| {
                if self.fast
                    && self.flow[2] == 1
                    && self.flow[0] == self.flow[4]
                    && self.flow[1] == self.flow[3]
                    && self.rail > 0
                    && self.flow[0] - self.flow[1] == self.rail
                {
                    self.proposal(4, [self.rail, 0], 0, 0)
                } else {
                    self.keep()
                }
            });
        [choice, paths[0], paths[1], paths[2]]
    }
    pub fn schedule(&self, answers: [Candidate; 4]) -> Vec<Size> {
        let [w, h] = self.size;
        let [a, b] = self.limit;
        let [u, v] = answers[0].size;
        let mut steps = vec![self.size, self.size, [u, v], self.size];
        for s in [
            [(w + (w + 3) / 4).min(a), h],
            [a, h],
            [w, b],
            [a, b],
            answers[1].size,
            answers[2].size,
            answers[3].size,
            [(u - 1).max(w), v],
            [(u + 1).min(a), v],
            [u, (v - 1).max(h)],
            [u, (v + 1).min(b)],
        ] {
            if !steps.contains(&s) {
                steps.push(s)
            }
        }
        if self.rail > 0 && self.rail <= a - w {
            let edge = w + self.rail;
            for x in [edge - 1, edge, (edge + 1).min(a)] {
                if !steps.contains(&[x, h]) {
                    steps.push([x, h])
                }
            }
        }
        steps.extend([[u, v], self.size]);
        steps
    }
}
pub fn report(a: &Input) -> Vec<String> {
    let answers = a.plan();
    let mut out = vec![];
    for (i, c) in answers.iter().enumerate() {
        out.push(format!(
            "LAB PLAN {i} {} {} {} {} {}",
            c.route, c.size[0], c.size[1], c.witness, c.target
        ));
    }
    for (i, [w, h]) in a.schedule(answers).iter().enumerate() {
        out.push(format!("LAB GOAL {i} {w} {h}"))
    }
    out
}
