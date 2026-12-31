//! Pure cold-start model. No app names, ids, clocks, plan stages or future facts.
//! All geometry is relative to the currently visible frame, in physical pixels.
//! -1 is an unanswered query. These are hypotheses, never permission to resize.
#[derive(Default, Clone)]
pub struct Zone {
    pub kind: i32,
    pub bound: [i32; 4],
    pub cells: Vec<[i32; 4]>,
}
#[derive(Default)]
pub struct Input {
    pub size: [i32; 2],
    // standard kind, client w/h, items, edit line pitch, header height,
    // horizontal page, range, vertical page, baseline scrolled, UIA item height
    pub scalar: [i32; 11],
    pub cols: Vec<i32>,
    pub areas: Vec<Zone>,
}
pub fn numbers(x: &[i32]) -> String {
    x.iter().map(i32::to_string).collect::<Vec<_>>().join(" ")
}
pub fn freeze(m: &Input, targets: &[[i32; 2]]) -> Vec<String> {
    let mut out = vec![format!(
        "LAB COLD {} {} {}",
        numbers(&m.size),
        numbers(&m.scalar),
        numbers(&m.cols)
    )
    .trim_end()
    .to_string()];
    for (g, z) in m.areas.iter().enumerate() {
        let cells = z.cells.iter().flatten().copied().collect::<Vec<_>>();
        out.push(format!(
            "LAB GROUP {g} {} {} {}",
            z.kind,
            numbers(&z.bound),
            numbers(&cells)
        ));
    }
    for (i, target) in targets.iter().enumerate() {
        out.push(format!("LAB GOAL {i} {}", numbers(target)));
    }
    out
}
fn fit(c: [i32; 4], w: i32, h: i32) -> bool {
    c[0] >= 0 && c[1] >= 0 && c[2] > 0 && c[3] > 0 && c[0] + c[2] <= w && c[1] + c[3] <= h
}
pub fn zone(z: &Zone, size: [i32; 2], target: [i32; 2]) -> [i32; 5] {
    let [tw, th] = target;
    let (dx, dy) = (tw - size[0], th - size[1]);
    let available = z.cells.len() as i32;
    let same = z.cells.iter().filter(|c| fit(**c, tw, th)).count() as i32;
    let [x, y, w, h] = z.bound;
    let (right, bottom) = ((x + w + dx).min(tw), (y + h + dy).min(th));
    let min = z.cells.iter().map(|c| c[2]).min().unwrap_or(-1);
    let mut flex = -1;
    let mut pack = -1;
    let mut geometric = -1;
    match z.kind {
        1 if available > 0 => {
            // Fully saturated strip vs spare room inferred from the right edge.
            flex = (min + (dx as f64 / available as f64).floor() as i32).max(0);
            let last = z.cells.iter().map(|c| c[0] + c[2]).max().unwrap();
            geometric = (min - (last - right).max(0).div_ceil_pos(available)).max(0);
        }
        2 | 3 | 6 => {
            // A single row keeps the leading controls at their positions.
            pack = z.cells.iter().filter(|c| fit(**c, right, th)).count() as i32;
        }
        4 => {
            // Vertical demand is independent of horizontal clipping here.
            pack = z.cells.iter().filter(|c| c[1] + c[3] <= bottom).count() as i32;
        }
        _ => (),
    }
    [available, same, pack, flex, geometric]
}
trait RoundUp {
    fn div_ceil_pos(self, den: i32) -> i32;
}
impl RoundUp for i32 {
    fn div_ceil_pos(self, den: i32) -> i32 {
        (self + den - 1) / den
    }
}
pub fn capacity(f: &Input, target: [i32; 2]) -> [i32; 6] {
    let [kind, w, h, n, edit_pitch, header, px, rx, _py, scrolled, row] = f.scalar;
    if kind == 0 || scrolled != 0 {
        return [-1; 6];
    }
    let cw = w + target[0] - f.size[0];
    let ch = h + target[1] - f.size[1];
    if cw <= 0 || ch <= 0 {
        return [-1; 6];
    }
    let mut out = [cw, ch, -1, -1, -1, -1];
    if kind == 1 && !f.cols.is_empty() {
        let mut right = 0;
        let mut total = 0;
        for v in &f.cols {
            right += v;
            if *v > 0 && right <= cw {
                total += 1
            }
        }
        out[2] = total;
    }
    let pitch = if kind == 1 { row } else { edit_pitch };
    if pitch > 0 && header >= 0 {
        let capacity = (ch - header).max(0) / pitch;
        out[3] = capacity;
        if n >= 0 {
            out[4] = n.min(capacity)
        }
    }
    if px > 0 && rx > 0 {
        out[5] = (px + target[0] - f.size[0]).max(0).min(rx)
    }
    out
}
pub fn predict(f: &Input, targets: &[[i32; 2]]) -> Vec<String> {
    let mut v = vec![];
    for (i, t) in targets.iter().enumerate() {
        v.push(format!("LAB PRE {i} {}", numbers(&capacity(f, *t))));
        for (g, z) in f.areas.iter().enumerate() {
            v.push(format!(
                "LAB VOTE {i} {g} {}",
                numbers(&zone(z, f.size, *t))
            ));
        }
    }
    v
}
#[cfg(test)]
mod test {
    use super::*;
    fn base() -> Input {
        Input {
            size: [820, 560],
            scalar: [1, 806, 440, 10, -1, 21, 806, 1000, 10, 0, 18],
            cols: vec![180, 250, 200, 140],
            areas: vec![],
        }
    }
    #[test]
    fn separate_axes() {
        let f = base();
        assert_eq!(capacity(&f, [720, 560]), [706, 440, 3, 23, 10, 706]);
        assert_eq!(capacity(&f, [820, 300]), [806, 180, 4, 8, 8, 806])
    }
    #[test]
    fn unknown_is_not_a_count() {
        assert_eq!(capacity(&Input::default(), [400, 300]), [-1; 6]);
        let mut f = base();
        f.scalar[9] = 1;
        assert_eq!(capacity(&f, [700, 300]), [-1; 6]);
        f.scalar[9] = 0;
        f.scalar[10] = -1;
        assert_eq!(capacity(&f, [700, 300])[3], -1)
    }
    #[test]
    fn limit_is_inclusive() {
        let f = base();
        assert_eq!(capacity(&f, [644, 500])[2], 3);
        assert_eq!(capacity(&f, [643, 500])[2], 2)
    }
    #[test]
    fn spare_space_differs_from_full() {
        let z = Zone {
            kind: 1,
            bound: [10, 30, 610, 40],
            cells: vec![[10, 32, 180, 35], [192, 32, 180, 35]],
        };
        assert_eq!(zone(&z, [720, 480], [519, 480]), [2, 2, -1, 79, 180])
    }
    #[test]
    fn no_hidden_threshold() {
        let z = Zone {
            kind: 5,
            bound: [0, 0, 700, 500],
            cells: vec![[0, 0, 200, 380]],
        };
        assert_eq!(zone(&z, [700, 500], [540, 500]), [1, 1, -1, -1, -1])
    }
}
